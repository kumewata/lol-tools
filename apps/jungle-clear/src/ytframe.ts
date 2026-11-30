// Talks to an embedded YouTube player over postMessage, the IFrame Player
// API's protocol, which needs no YouTube script in the page.

const ORIGIN = "https://www.youtube-nocookie.com";

/**
 * Asks the player in `frame` for its events once it loads, hands each to
 * `onEvent`, and returns the function that sends it a command (`seekTo`, ...).
 */
export function connect(
  frame: HTMLIFrameElement,
  onEvent: (event: string, info: unknown) => void,
): (func: string, args?: unknown[]) => void {
  const post = (message: object) => frame.contentWindow?.postMessage(JSON.stringify(message), ORIGIN);
  frame.addEventListener("load", () => {
    if (frame.src) post({ event: "listening", id: 1, channel: "widget" });
  });
  window.addEventListener("message", (e) => {
    if (e.origin !== ORIGIN || e.source !== frame.contentWindow || typeof e.data !== "string") return;
    let data: { event?: unknown; info?: unknown };
    try {
      data = JSON.parse(e.data);
    } catch {
      return;
    }
    if (typeof data.event === "string") onEvent(data.event, data.info);
  });
  return (func, args = []) => post({ event: "command", func, args, id: 1, channel: "widget" });
}
