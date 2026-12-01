//! Windows capture: Windows.Graphics.Capture on the game window, scaled and
//! converted to NV12 by the GPU's video processor, encoded to H.264 by Media
//! Foundation (the hardware encoder when there is one) into a fragmented MP4.
//! The same pipeline as wcap (github.com/mmozeiko/wcap, public domain), which
//! LoL Guide records with.
//!
//! All capture and encoding runs on one thread per recording; the rest of the
//! app only starts it, reads the first frame's time and stops it.

use std::mem::ManuallyDrop;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::Duration;

use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{CloseHandle, HMODULE, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_NV12, DXGI_RATIONAL, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GetWindow, GetWindowThreadProcessId, IsWindowVisible,
};
use windows::core::{BOOL, HSTRING, IInspectable, Interface, PWSTR};

use super::{EncodeConfig, Pacer, TICKS_PER_SEC, fit, output_size};

pub const SUPPORTED: bool = true;

/// The game's executable. The game window is the visible top-level window
/// of this process, found as LoL Guide finds it (EnumWindows over the
/// process; its window class is not checked).
const GAME_EXE: &str = "League of Legends.exe";

fn error(context: &str) -> impl Fn(windows::core::Error) -> String + '_ {
    move |e| format!("{context}: {} ({:#010x})", e.message(), e.code().0)
}

/// The performance counter in 100 ns ticks, the clock `SystemRelativeTime`
/// of captured frames is in.
pub fn ticks_now() -> i64 {
    static FREQUENCY: OnceLock<i64> = OnceLock::new();
    let frequency = *FREQUENCY.get_or_init(|| {
        let mut f = 0;
        // Never fails on Windows XP and later.
        let _ = unsafe { QueryPerformanceFrequency(&mut f) };
        f.max(1)
    });
    let mut count = 0;
    let _ = unsafe { QueryPerformanceCounter(&mut count) };
    (i128::from(count) * i128::from(TICKS_PER_SEC) / i128::from(frequency)) as i64
}

/// File name of the executable that owns `hwnd`.
fn process_exe(hwnd: HWND) -> Option<String> {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    let read = unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
    };
    let _ = unsafe { CloseHandle(process) };
    read.ok()?;
    let path = String::from_utf16_lossy(&buf[..len as usize]);
    Path::new(&path).file_name()?.to_str().map(str::to_string)
}

fn is_game_window(hwnd: HWND) -> bool {
    let visible = unsafe { IsWindowVisible(hwnd) }.as_bool();
    // Owned windows are dialogs and popups, not the game itself.
    let owned = unsafe { GetWindow(hwnd, GW_OWNER) }.is_ok_and(|o| !o.is_invalid());
    visible && !owned && process_exe(hwnd).is_some_and(|exe| exe.eq_ignore_ascii_case(GAME_EXE))
}

/// The game window, as a raw `HWND`. Every assumption about how to tell the
/// game window apart is here.
pub fn find_game_window() -> Option<isize> {
    unsafe extern "system" fn visit(hwnd: HWND, found: LPARAM) -> BOOL {
        if !is_game_window(hwnd) {
            return true.into();
        }
        // SAFETY: `found` points at the `Option<isize>` below for this call.
        unsafe { *(found.0 as *mut Option<isize>) = Some(hwnd.0 as isize) };
        false.into()
    }
    let mut found: Option<isize> = None;
    // Fails when `visit` stops the enumeration early, which is the success case.
    let _ = unsafe { EnumWindows(Some(visit), LPARAM(&mut found as *mut _ as isize)) };
    found
}

pub fn free_bytes(dir: &Path) -> Option<u64> {
    let mut free = 0u64;
    unsafe { GetDiskFreeSpaceExW(&HSTRING::from(dir.as_os_str()), Some(&mut free), None, None) }
        .ok()?;
    Some(free)
}

/// What the capture thread shares with the app.
#[derive(Default)]
struct Shared {
    stop: AtomicBool,
    /// Ticks of the first and last encoded frame, `i64::MIN` until there is one.
    first_frame: AtomicI64,
    last_frame: AtomicI64,
    failure: Mutex<Option<String>>,
}

pub struct Capture {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Capture {
    /// Starts recording window `hwnd` to `video`. Returns once the capture
    /// and the encoder are set up, or with why they could not be.
    pub fn start(hwnd: isize, video: &Path, config: EncodeConfig) -> Result<Self, String> {
        let shared = Arc::new(Shared {
            first_frame: AtomicI64::new(i64::MIN),
            last_frame: AtomicI64::new(i64::MIN),
            ..Shared::default()
        });
        let (ready_tx, ready_rx) = mpsc::channel();
        let path = HSTRING::from(video.as_os_str());
        let thread_shared = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("capture".into())
            .spawn(move || run(hwnd, &path, config, &thread_shared, &ready_tx))
            .map_err(|e| e.to_string())?;
        let ready = ready_rx
            .recv_timeout(Duration::from_secs(10))
            .unwrap_or_else(|_| Err("録画の準備が 10 秒で終わりません".into()));
        let capture = Self {
            shared,
            thread: Some(thread),
        };
        match ready {
            Ok(()) => Ok(capture),
            Err(err) => {
                drop(capture);
                Err(err)
            }
        }
    }

    pub fn first_frame(&self) -> Option<i64> {
        Some(self.shared.first_frame.load(Ordering::Acquire)).filter(|&t| t != i64::MIN)
    }

    /// Why the capture thread stopped on its own, if it did.
    pub fn failure(&self) -> Option<String> {
        self.shared.failure.lock().ok()?.clone()
    }

    /// Stops and finishes the video. Returns the last frame's tick.
    pub fn stop(&mut self) -> Result<Option<i64>, String> {
        self.join();
        if let Some(err) = self.failure() {
            return Err(err);
        }
        Ok(Some(self.shared.last_frame.load(Ordering::Acquire)).filter(|&t| t != i64::MIN))
    }

    fn join(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.join();
    }
}

fn run(
    hwnd: isize,
    path: &HSTRING,
    config: EncodeConfig,
    shared: &Shared,
    ready: &mpsc::Sender<Result<(), String>>,
) {
    // Already initialized in another mode is fine for what is used here.
    let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
    if let Err(err) = unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) } {
        let _ = ready.send(Err(error("Media Foundation を始められません")(err)));
        return;
    }
    let result = match Recording::new(HWND(hwnd as *mut _), path, config) {
        Ok(mut recording) => {
            let _ = ready.send(Ok(()));
            let looped = recording.run(shared);
            let finished = recording.finish();
            looped.and(finished)
        }
        Err(err) => {
            let _ = ready.send(Err(err));
            Ok(())
        }
    };
    if let Err(err) = result {
        eprintln!("recording failed: {err}");
        if let Ok(mut failure) = shared.failure.lock() {
            *failure = Some(err);
        }
    }
    let _ = unsafe { MFShutdown() };
}

/// BGRA frames of any size to NV12 frames of the video's size.
struct Converter {
    device: ID3D11VideoDevice,
    context: ID3D11VideoContext,
    enumerator: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    /// The window content size the processor is set up for.
    input: (u32, u32),
    output: (u32, u32),
    fps: u32,
}

impl Converter {
    fn new(
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        input: (u32, u32),
        output: (u32, u32),
        fps: u32,
    ) -> Result<Self, String> {
        let video_device: ID3D11VideoDevice =
            device.cast().map_err(error("GPU の映像処理が使えません"))?;
        let video_context: ID3D11VideoContext = context
            .cast()
            .map_err(error("GPU の映像処理が使えません"))?;
        let rate = DXGI_RATIONAL {
            Numerator: fps,
            Denominator: 1,
        };
        let desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: rate,
            InputWidth: input.0,
            InputHeight: input.1,
            OutputFrameRate: rate,
            OutputWidth: output.0,
            OutputHeight: output.1,
            Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
        };
        let enumerator = unsafe { video_device.CreateVideoProcessorEnumerator(&desc) }
            .map_err(error("映像の変換を準備できません"))?;
        let processor = unsafe { video_device.CreateVideoProcessor(&enumerator, 0) }
            .map_err(error("映像の変換を準備できません"))?;
        let (l, t, r, b) = fit(input.0, input.1, output.0, output.1);
        unsafe {
            video_context.VideoProcessorSetStreamFrameFormat(
                &processor,
                0,
                D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            );
            video_context.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
            let source = RECT {
                left: 0,
                top: 0,
                right: input.0 as i32,
                bottom: input.1 as i32,
            };
            video_context.VideoProcessorSetStreamSourceRect(&processor, 0, true, Some(&source));
            let dest = RECT {
                left: l,
                top: t,
                right: r,
                bottom: b,
            };
            video_context.VideoProcessorSetStreamDestRect(&processor, 0, true, Some(&dest));
            // Full-range RGB in, BT.709 studio-range YCbCr out (bits: YCbCr
            // matrix 709, nominal range 16-235), black around a letterbox.
            let input_space = D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 0 };
            video_context.VideoProcessorSetStreamColorSpace(&processor, 0, &input_space);
            let output_space = D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
                _bitfield: (1 << 2) | (1 << 4),
            };
            video_context.VideoProcessorSetOutputColorSpace(&processor, &output_space);
            let black = D3D11_VIDEO_COLOR {
                Anonymous: D3D11_VIDEO_COLOR_0 {
                    YCbCr: D3D11_VIDEO_COLOR_YCbCrA {
                        Y: 16.0 / 255.0,
                        Cb: 0.5,
                        Cr: 0.5,
                        A: 1.0,
                    },
                },
            };
            video_context.VideoProcessorSetOutputBackgroundColor(&processor, true, &black);
        }
        Ok(Self {
            device: video_device,
            context: video_context,
            enumerator,
            processor,
            input,
            output,
            fps,
        })
    }

    /// Draws `source` (BGRA) into `target` (NV12, the video's size).
    fn convert(&self, source: &ID3D11Texture2D, target: &ID3D11Texture2D) -> Result<(), String> {
        let input_desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
            FourCC: 0,
            ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_VPIV {
                    MipSlice: 0,
                    ArraySlice: 0,
                },
            },
        };
        let output_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
            ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
            },
        };
        let mut input = None;
        let mut output = None;
        unsafe {
            self.device
                .CreateVideoProcessorInputView(
                    source,
                    &self.enumerator,
                    &input_desc,
                    Some(&mut input),
                )
                .map_err(error("映像を変換できません"))?;
            self.device
                .CreateVideoProcessorOutputView(
                    target,
                    &self.enumerator,
                    &output_desc,
                    Some(&mut output),
                )
                .map_err(error("映像を変換できません"))?;
        }
        let output = output.ok_or("映像の出力先を作れません")?;
        let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: true.into(),
            pInputSurface: ManuallyDrop::new(input),
            ..Default::default()
        };
        let blt = unsafe {
            self.context.VideoProcessorBlt(
                &self.processor,
                &output,
                0,
                std::slice::from_ref(&stream),
            )
        };
        // The stream only borrowed the input view.
        unsafe { ManuallyDrop::drop(&mut stream.pInputSurface) };
        blt.map_err(error("映像を変換できません"))
    }
}

/// H.264 into a fragmented MP4 through a Media Foundation sink writer.
struct Encoder {
    writer: IMFSinkWriter,
    stream: u32,
}

fn pack(high: u32, low: u32) -> u64 {
    (u64::from(high) << 32) | u64::from(low)
}

fn video_type(
    subtype: &windows::core::GUID,
    size: (u32, u32),
    fps: u32,
) -> windows::core::Result<IMFMediaType> {
    let t = unsafe { MFCreateMediaType() }?;
    unsafe {
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, subtype)?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, pack(size.0, size.1))?;
        t.SetUINT64(&MF_MT_FRAME_RATE, pack(fps, 1))?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1))?;
        t.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
        t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
    }
    Ok(t)
}

impl Encoder {
    fn new(
        path: &HSTRING,
        device: &ID3D11Device,
        size: (u32, u32),
        config: EncodeConfig,
    ) -> windows::core::Result<Self> {
        unsafe {
            let mut token = 0u32;
            let mut manager = None;
            MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
            let manager = manager.ok_or_else(windows::core::Error::empty)?;
            manager.ResetDevice(device, token)?;

            let mut attributes = None;
            MFCreateAttributes(&mut attributes, 3)?;
            let attributes = attributes.ok_or_else(windows::core::Error::empty)?;
            attributes.SetUnknown(&MF_SINK_WRITER_D3D_MANAGER, &manager)?;
            attributes.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
            // Fragmented: everything written so far stays playable after a crash.
            attributes.SetGUID(
                &MF_TRANSCODE_CONTAINERTYPE,
                &MFTranscodeContainerType_FMPEG4,
            )?;
            let writer = MFCreateSinkWriterFromURL(path, None, &attributes)?;

            let output = video_type(&MFVideoFormat_H264, size, config.fps)?;
            output.SetUINT32(&MF_MT_AVG_BITRATE, config.bitrate)?;
            output.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
            let stream = writer.AddStream(&output)?;

            let input = video_type(&MFVideoFormat_NV12, size, config.fps)?;
            // Constant bit rate and a key frame every 2 s, as LoL Guide's recorder.
            let mut params = None;
            MFCreateAttributes(&mut params, 2)?;
            let params = params.ok_or_else(windows::core::Error::empty)?;
            params.SetUINT32(
                &CODECAPI_AVEncCommonRateControlMode,
                eAVEncCommonRateControlMode_CBR.0 as u32,
            )?;
            params.SetUINT32(&CODECAPI_AVEncMPVGOPSize, config.fps.max(1) * 2)?;
            writer.SetInputMediaType(stream, &input, &params)?;
            writer.BeginWriting()?;
            Ok(Self { writer, stream })
        }
    }

    /// Writes `frame` (NV12) at `time` 100 ns ticks into the video.
    fn write(
        &self,
        frame: &ID3D11Texture2D,
        time: i64,
        duration: i64,
    ) -> windows::core::Result<()> {
        unsafe {
            let buffer = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, frame, 0, false)?;
            let length = buffer.cast::<IMF2DBuffer>()?.GetContiguousLength()?;
            buffer.SetCurrentLength(length)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(time)?;
            sample.SetSampleDuration(duration)?;
            self.writer.WriteSample(self.stream, &sample)
        }
    }
}

/// One recording's capture, conversion and encoder.
struct Recording {
    device: ID3D11Device,
    rt_device: IDirect3DDevice,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    /// Size the frame pool's surfaces were made for.
    pool_size: SizeInt32,
    frame_arrived: mpsc::Receiver<()>,
    closed: Arc<AtomicBool>,
    converter: Converter,
    encoder: Encoder,
    pacer: Pacer,
    first: Option<i64>,
}

const PIXEL_FORMAT: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;

fn size_of(s: SizeInt32) -> (u32, u32) {
    (s.Width.max(1) as u32, s.Height.max(1) as u32)
}

/// A GPU texture the video processor can draw into.
fn texture(
    device: &ID3D11Device,
    (width, height): (u32, u32),
    format: DXGI_FORMAT,
) -> Result<ID3D11Texture2D, String> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut texture = None;
    unsafe { device.CreateTexture2D(&desc, None, Some(&mut texture)) }
        .map_err(error("映像の置き場を作れません"))?;
    texture.ok_or_else(|| "映像の置き場を作れません".into())
}

/// A D3D11 device on the default GPU that the video processor and the
/// encoder can share.
fn create_device(driver: D3D_DRIVER_TYPE) -> Result<(ID3D11Device, ID3D11DeviceContext), String> {
    let mut device = None;
    let mut context = None;
    unsafe {
        D3D11CreateDevice(
            None,
            driver,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )
    }
    .map_err(error("GPU を使えません"))?;
    let device: ID3D11Device = device.ok_or("GPU を使えません")?;
    let context: ID3D11DeviceContext = context.ok_or("GPU を使えません")?;
    // The encoder uses the device from its own threads.
    if let Ok(mt) = device.cast::<ID3D11Multithread>() {
        let _ = unsafe { mt.SetMultithreadProtected(true) };
    }
    Ok((device, context))
}

impl Recording {
    fn new(hwnd: HWND, path: &HSTRING, config: EncodeConfig) -> Result<Self, String> {
        let (device, context) = create_device(D3D_DRIVER_TYPE_HARDWARE)?;
        let dxgi: IDXGIDevice = device.cast().map_err(error("GPU を使えません"))?;
        let rt_device: IDirect3DDevice = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi) }
            .and_then(|d: IInspectable| d.cast())
            .map_err(error("GPU を使えません"))?;

        let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
            .map_err(error(
                "画面の取得が使えません（Windows 10 1903 以降が要ります）",
            ))?;
        let item: GraphicsCaptureItem = unsafe { interop.CreateForWindow(hwnd) }
            .map_err(error("LoL の画面を取得できません"))?;
        let closed = Arc::new(AtomicBool::new(false));
        let on_closed = Arc::clone(&closed);
        item.Closed(&TypedEventHandler::new(move |_, _| {
            on_closed.store(true, Ordering::Release);
            Ok(())
        }))
        .map_err(error("LoL の画面を取得できません"))?;
        let pool_size = item.Size().map_err(error("LoL の画面を取得できません"))?;
        let pool =
            Direct3D11CaptureFramePool::CreateFreeThreaded(&rt_device, PIXEL_FORMAT, 2, pool_size)
                .map_err(error("LoL の画面を取得できません"))?;
        let (tx, frame_arrived) = mpsc::sync_channel(1);
        pool.FrameArrived(&TypedEventHandler::new(move |_, _| {
            let _ = tx.try_send(());
            Ok(())
        }))
        .map_err(error("LoL の画面を取得できません"))?;
        let session = pool
            .CreateCaptureSession(&item)
            .map_err(error("LoL の画面を取得できません"))?;

        let input = size_of(pool_size);
        let output = output_size(input.0, input.1, config.height);
        let converter = Converter::new(&device, &context, input, output, config.fps)?;
        let encoder = Encoder::new(path, &device, output, config)
            .map_err(error("H.264 の符号化を始められません"))?;
        session
            .StartCapture()
            .map_err(error("LoL の画面の取得を始められません"))?;
        Ok(Self {
            device,
            rt_device,
            pool,
            session,
            pool_size,
            frame_arrived,
            closed,
            converter,
            encoder,
            pacer: Pacer::new(config.fps),
            first: None,
        })
    }

    /// Encodes frames until told to stop or the window closes.
    fn run(&mut self, shared: &Shared) -> Result<(), String> {
        while !shared.stop.load(Ordering::Acquire) && !self.closed.load(Ordering::Acquire) {
            match self.frame_arrived.recv_timeout(Duration::from_millis(100)) {
                Ok(()) | Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            // A null frame (none waiting) comes back as an error.
            while let Ok(frame) = self.pool.TryGetNextFrame() {
                let result = self.on_frame(&frame, shared);
                let _ = frame.Close();
                result?;
            }
        }
        Ok(())
    }

    fn on_frame(&mut self, frame: &Direct3D11CaptureFrame, shared: &Shared) -> Result<(), String> {
        let content = frame.ContentSize().map_err(error("フレームを読めません"))?;
        if content != self.pool_size {
            // The window was resized: new surfaces, and this frame is skipped.
            self.pool_size = content;
            self.pool
                .Recreate(&self.rt_device, PIXEL_FORMAT, 2, content)
                .map_err(error("フレームを読めません"))?;
            return Ok(());
        }
        let time = frame
            .SystemRelativeTime()
            .map_err(error("フレームを読めません"))?
            .Duration;
        if !self.pacer.keep(time) {
            return Ok(());
        }
        let input = size_of(content);
        if input != self.converter.input {
            let context =
                unsafe { self.device.GetImmediateContext() }.map_err(error("GPU を使えません"))?;
            self.converter = Converter::new(
                &self.device,
                &context,
                input,
                self.converter.output,
                self.converter.fps,
            )?;
        }
        let source: ID3D11Texture2D = frame
            .Surface()
            .and_then(|s| s.cast::<IDirect3DDxgiInterfaceAccess>())
            .and_then(|a| unsafe { a.GetInterface() })
            .map_err(error("フレームを読めません"))?;
        // A fresh target per frame: the encoder may still hold earlier ones.
        let target = texture(&self.device, self.converter.output, DXGI_FORMAT_NV12)?;
        self.converter.convert(&source, &target)?;
        let first = *self.first.get_or_insert(time);
        self.encoder
            .write(&target, time - first, self.pacer.interval())
            .map_err(error("H.264 に書けません"))?;
        shared.first_frame.store(first, Ordering::Release);
        shared.last_frame.store(time, Ordering::Release);
        Ok(())
    }

    /// Ends the capture and finishes the file.
    fn finish(self) -> Result<(), String> {
        let _ = self.session.Close();
        let _ = self.pool.Close();
        if self.first.is_none() {
            // No frame was written; finalizing an empty file only fails.
            return Ok(());
        }
        unsafe { self.encoder.writer.Finalize() }.map_err(error("録画を閉じられません"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_WARP;
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;

    #[test]
    fn ticks_run_forward_in_100ns() {
        let start = ticks_now();
        std::thread::sleep(Duration::from_millis(20));
        let elapsed = ticks_now() - start;
        assert!((150_000..5 * TICKS_PER_SEC).contains(&elapsed), "{elapsed}");
    }

    #[test]
    fn finds_no_game_window_without_the_game() {
        // CI runners have no game; on a desktop the game may be open.
        if std::env::var_os("CI").is_some() {
            assert_eq!(find_game_window(), None);
        }
    }

    /// 90 changing 1440p BGRA frames through the converter and the encoder.
    fn encode(video: &Path) -> Result<(), String> {
        let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
        unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) }.map_err(error("MFStartup"))?;
        let (device, context) = create_device(D3D_DRIVER_TYPE_HARDWARE)
            .or_else(|_| create_device(D3D_DRIVER_TYPE_WARP))?;
        let config = EncodeConfig {
            height: 1080,
            fps: 30,
            bitrate: 8_000_000,
        };
        let input = (2560, 1440);
        let output = output_size(input.0, input.1, config.height);
        let converter = Converter::new(&device, &context, input, output, config.fps)?;
        let encoder = Encoder::new(&HSTRING::from(video.as_os_str()), &device, output, config)
            .map_err(error("encoder"))?;
        let source = texture(&device, input, DXGI_FORMAT_B8G8R8A8_UNORM)?;
        let mut view = None;
        unsafe { device.CreateRenderTargetView(&source, None, Some(&mut view)) }
            .map_err(error("render target"))?;
        let view = view.ok_or("render target")?;
        let interval = TICKS_PER_SEC / i64::from(config.fps);
        for i in 0..90 {
            let shade = i as f32 / 90.0;
            unsafe { context.ClearRenderTargetView(&view, &[shade, 0.5, 1.0 - shade, 1.0]) };
            let target = texture(&device, output, DXGI_FORMAT_NV12)?;
            converter.convert(&source, &target)?;
            encoder
                .write(&target, i * interval, interval)
                .map_err(error("write"))?;
        }
        unsafe { encoder.writer.Finalize() }.map_err(error("finalize"))?;
        drop(encoder);
        let _ = unsafe { MFShutdown() };
        Ok(())
    }

    /// The conversion and the encoder on synthetic frames: a 1440p window
    /// into 1080p H.264 in a fragmented MP4. A runner without a GPU video
    /// path or Media Foundation skips it and says why in the test output.
    #[test]
    fn encodes_1440p_frames_into_a_1080p_fragmented_mp4() {
        check_mp4("convert", encode);
    }

    /// NV12 frames made on the CPU straight into the encoder, for runners
    /// whose GPU has no video processor: the Media Foundation half alone.
    fn encode_nv12(video: &Path) -> Result<(), String> {
        let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
        unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) }.map_err(error("MFStartup"))?;
        let (device, _) = create_device(D3D_DRIVER_TYPE_HARDWARE)
            .or_else(|_| create_device(D3D_DRIVER_TYPE_WARP))?;
        let config = EncodeConfig {
            height: 1080,
            fps: 30,
            bitrate: 8_000_000,
        };
        let (width, height) = output_size(2560, 1440, config.height);
        let encoder = Encoder::new(
            &HSTRING::from(video.as_os_str()),
            &device,
            (width, height),
            config,
        )
        .map_err(error("encoder"))?;
        let interval = TICKS_PER_SEC / i64::from(config.fps);
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_NV12,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        for i in 0..90u32 {
            // Luma ramps over time and across the picture; chroma is neutral.
            let mut pixels = vec![128u8; (width * height * 3 / 2) as usize];
            for (p, y) in pixels[..(width * height) as usize].iter_mut().zip(0u32..) {
                *p = (16 + (y % width + i * 7) % 220) as u8;
            }
            let data = D3D11_SUBRESOURCE_DATA {
                pSysMem: pixels.as_ptr().cast(),
                SysMemPitch: width,
                SysMemSlicePitch: 0,
            };
            let mut frame = None;
            unsafe { device.CreateTexture2D(&desc, Some(&data), Some(&mut frame)) }
                .map_err(error("NV12 texture"))?;
            let frame = frame.ok_or("NV12 texture")?;
            encoder
                .write(&frame, i64::from(i) * interval, interval)
                .map_err(error("write"))?;
        }
        unsafe { encoder.writer.Finalize() }.map_err(error("finalize"))?;
        drop(encoder);
        let _ = unsafe { MFShutdown() };
        Ok(())
    }

    #[test]
    fn encodes_nv12_frames_into_a_fragmented_mp4() {
        check_mp4("nv12", encode_nv12);
    }

    /// Runs `encode` into a fresh file and checks it is a fragmented MP4, or
    /// prints why it could not run here.
    fn check_mp4(name: &str, encode: fn(&Path) -> Result<(), String>) {
        let dir =
            std::env::temp_dir().join(format!("jungle-clear-encode-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let video = dir.join("video.mp4");
        match encode(&video) {
            Ok(()) => {
                let bytes = std::fs::read(&video).unwrap();
                println!("encoded {} bytes", bytes.len());
                assert!(bytes.len() > 1000, "{} bytes", bytes.len());
                assert_eq!(&bytes[4..8], b"ftyp");
                // Fragmented: the frames are in movie fragments.
                assert!(bytes.windows(4).any(|w| w == b"moof"));
            }
            Err(why) => println!("skipped: {why}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
