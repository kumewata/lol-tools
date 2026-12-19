"""Unified CLI entry point for lol-tools."""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import tempfile
from datetime import datetime
from pathlib import Path
from typing import Iterable

import typer
from dotenv import load_dotenv
from rich.console import Console

from lol_vod_analyzer.main import app as vod_app
from lol_vod_analyzer.system_tools import install_hint
from lol_tools.matchup import app as matchup_app
from lol_tools.runes import app as runes_app
from lol_tools.coach import auth_app

try:
    from lol_dashboard.cli import app as dashboard_app
except ModuleNotFoundError as e:
    # Only swallow when the lol_dashboard package itself isn't installed.
    # Sub-module errors (e.g., lol_dashboard.cli importing a missing sibling)
    # or missing third-party deps (e.g., duckdb) should bubble up so that
    # real bugs are not silently hidden behind an "optional dashboard" facade.
    if e.name == "lol_dashboard":
        dashboard_app = None
    else:
        raise

try:
    from lol_practice.cli import app as practice_app
except ModuleNotFoundError as e:
    if e.name == "lol_practice":
        practice_app = None
    else:
        raise

# Repo root = src/lol_tools/cli.py -> src/lol_tools -> src -> lol-tools/
REPO_ROOT = Path(__file__).parent.parent.parent
ENV_PATH = REPO_ROOT / ".env"
ENV_EXAMPLE_PATH = REPO_ROOT / ".env.example"
console = Console()

app = typer.Typer(
    help="League of Legends 上達支援ツール群",
    rich_markup_mode="markdown",
)
replay_app = typer.Typer(help="自分のリプレイ動画分析")


# Mount subcommands
app.add_typer(vod_app, name="vod", help="動画分析（解説動画・プレイ動画）")
app.add_typer(matchup_app, name="matchup", help="対面・ピック傾向サマリ")
app.add_typer(runes_app, name="runes", help="ルーン（キーストーン）別の比較")
app.add_typer(replay_app, name="replay", help="自分のリプレイ動画分析")
app.add_typer(auth_app, name="auth", help="外部サービスへのログイン（ChatGPT）")
if dashboard_app is not None:
    app.add_typer(dashboard_app, name="dashboard", help="成長トレンドダッシュボード")
if practice_app is not None:
    app.add_typer(practice_app, name="practice", help="練習プラン（list/show/status）")


def _load_env() -> None:
    load_dotenv(ENV_PATH)


def _read_env_file(path: Path) -> dict[str, str]:
    values: dict[str, str] = {}
    if not path.exists():
        return values

    for raw_line in path.read_text(encoding="utf-8").splitlines():
        line = raw_line.strip()
        if not line or line.startswith("#") or "=" not in line:
            continue
        key, value = line.split("=", 1)
        values[key.strip()] = value.strip()
    return values


def _write_env_file(path: Path, values: dict[str, str]) -> None:
    ordered_keys: Iterable[str] = (
        "RIOT_API_KEY",
        "GOOGLE_API_KEY",
        "DEFAULT_RIOT_ID",
        "DEFAULT_COUNT",
    )
    lines: list[str] = []
    seen: set[str] = set()

    for key in ordered_keys:
        if key in values:
            lines.append(f"{key}={values[key]}")
            seen.add(key)

    for key, value in values.items():
        if key in seen:
            continue
        lines.append(f"{key}={value}")

    path.write_text("\n".join(lines) + "\n", encoding="utf-8")


def _upsert_env_values(path: Path, updates: dict[str, str]) -> dict[str, str]:
    values = _read_env_file(path)
    values.update({k: v for k, v in updates.items() if v != ""})
    _write_env_file(path, values)
    return values


def _status_icon(ok: bool) -> str:
    return "[green]OK[/]" if ok else "[red]NG[/]"


def _is_valid_riot_id(value: str) -> bool:
    if "#" not in value:
        return False
    game_name, tag_line = value.rsplit("#", 1)
    return bool(game_name.strip()) and bool(tag_line.strip())


def _detect_node_major(node_path: str) -> int | None:
    try:
        result = subprocess.run(
            [node_path, "--version"], capture_output=True, text=True, check=True
        )
    except (subprocess.CalledProcessError, FileNotFoundError):
        return None
    head = result.stdout.strip().lstrip("v").split(".", 1)[0]
    return int(head) if head.isdigit() else None


def _doctor_checks() -> list[tuple[str, bool, str]]:
    env_values = _read_env_file(ENV_PATH)
    _load_env()

    ffmpeg_path = shutil.which("ffmpeg")
    ffprobe_path = shutil.which("ffprobe")
    node_path = shutil.which("node")
    node_major = _detect_node_major(node_path) if node_path else None
    node_ok = node_path is not None and node_major is not None and node_major >= 18
    npm_path = shutil.which("npm")
    review_output_dir = REPO_ROOT / "packages" / "lol_review" / "output"
    vod_output_dir = REPO_ROOT / "packages" / "lol_vod_analyzer" / "output"
    dashboard_db = REPO_ROOT / "packages" / "lol_dashboard" / "data" / "lol_history.duckdb"
    dashboard_node_modules = REPO_ROOT / "packages" / "lol_dashboard" / "evidence" / "node_modules"

    return [
        (
            ".env",
            ENV_PATH.exists(),
            f"見つかりません。`cp .env.example .env` または `uv run lol-tools init` を実行してください。"
            if not ENV_PATH.exists()
            else f"設定ファイル: {ENV_PATH}",
        ),
        (
            "RIOT_API_KEY",
            bool(os.environ.get("RIOT_API_KEY")),
            "未設定です。通常は `.env` に RIOT_API_KEY を設定してください。"
            if not os.environ.get("RIOT_API_KEY")
            else "試合データ分析を実行できます。",
        ),
        (
            "GOOGLE_API_KEY",
            bool(os.environ.get("GOOGLE_API_KEY")),
            "未設定です。通常は `.env` に GOOGLE_API_KEY を設定してください。"
            if not os.environ.get("GOOGLE_API_KEY")
            else "動画分析を実行できます。",
        ),
        (
            "DEFAULT_RIOT_ID",
            bool(env_values.get("DEFAULT_RIOT_ID")),
            "未設定です。`lol-tools review` を引数なしで使うなら DEFAULT_RIOT_ID を設定してください。"
            if not env_values.get("DEFAULT_RIOT_ID")
            else f"既定の Riot ID: {env_values['DEFAULT_RIOT_ID']}",
        ),
        (
            "ffmpeg",
            ffmpeg_path is not None,
            "見つかりません。ローカル動画の音声抽出や録画例を使うなら導入してください。 "
            + install_hint("ffmpeg")
            if ffmpeg_path is None
            else f"実行ファイル: {ffmpeg_path}",
        ),
        (
            "ffprobe",
            ffprobe_path is not None,
            "見つかりません。ローカル動画分析には ffprobe が必要です。 "
            + install_hint("ffprobe")
            if ffprobe_path is None
            else f"実行ファイル: {ffprobe_path}",
        ),
        (
            "node",
            node_ok,
            "見つかりません。Evidence.dev ダッシュボードを使うなら Node.js (>=18) を導入してください（mise install または brew install node）。"
            if node_path is None
            else (
                f"v{node_major} は古すぎます。Node >= 18 が必要です。"
                if node_major is not None and node_major < 18
                else f"実行ファイル: {node_path} (v{node_major})"
            ),
        ),
        (
            "npm",
            npm_path is not None,
            "見つかりません。`lol-tools dashboard serve` / `build` には npm が必要です。"
            if npm_path is None
            else f"実行ファイル: {npm_path}",
        ),
        (
            "dashboard DB",
            dashboard_db.exists(),
            "未生成です。`lol-tools dashboard backfill` で初期化できます。"
            if not dashboard_db.exists()
            else f"DuckDB: {dashboard_db}",
        ),
        (
            "Evidence.dev",
            dashboard_node_modules.exists(),
            "未セットアップです。`cd packages/lol_dashboard/evidence && npm install` を実行してください。"
            if not dashboard_node_modules.exists()
            else "node_modules 確認済み",
        ),
        (
            "出力先",
            True,
            f"review: {review_output_dir} / vod: {vod_output_dir}",
        ),
    ]


def _resolve_default_riot_id(riot_id: str | None) -> str:
    _load_env()

    resolved = riot_id or os.environ.get("DEFAULT_RIOT_ID", "")
    if not _is_valid_riot_id(resolved):
        console.print("[red]Error:[/] Riot ID は `ゲーム名#タグライン` 形式で指定してください。")
        console.print("例: `uv run lol-tools replay analyze ~/Desktop/replay.mov --riot-id \"SummonerName#JP1\"`")
        console.print("または `.env` に `DEFAULT_RIOT_ID=ゲーム名#タグライン` を設定してください。")
        console.print("設定確認: `uv run lol-tools doctor`")
        console.print("対話式セットアップ: `uv run lol-tools init`")
        raise typer.Exit(1)

    return resolved


def _latest_findings_path() -> Path:
    return REPO_ROOT / "packages" / "lol_review" / "output" / "latest_findings.json"


def _run_review_for_replay(riot_id: str, review_count: int) -> Path:
    from lol_review.cli import report as click_report

    click_report.main(
        [riot_id, "--count", str(review_count), "--no-open"],
        standalone_mode=False,
    )

    findings_path = _latest_findings_path()
    if not findings_path.exists():
        console.print("[red]Error:[/] 試合データ JSON の生成に失敗しました。")
        raise typer.Exit(1)
    return findings_path


def _build_selected_match_findings(findings: dict, match_index: int) -> dict:
    matches = findings.get("matches", [])
    player_stats = findings.get("player_stats", [])

    if not matches:
        console.print("[red]Error:[/] 試合データが見つかりませんでした。")
        raise typer.Exit(1)

    if match_index >= len(matches):
        console.print(
            f"[red]Error:[/] match-index {match_index} は範囲外です。"
            f"取得できた試合数は {len(matches)} 件です。"
        )
        raise typer.Exit(1)

    selected = dict(findings)
    selected["matches"] = [matches[match_index]]
    selected["player_stats"] = [player_stats[match_index]] if match_index < len(player_stats) else []
    return selected


def _write_selected_match_data(findings: dict) -> Path:
    with tempfile.NamedTemporaryFile(
        mode="w",
        suffix=".json",
        prefix="lol_tools_replay_",
        delete=False,
        encoding="utf-8",
    ) as tmp:
        json.dump(findings, tmp, ensure_ascii=False, indent=2)
        tmp.write("\n")
        return Path(tmp.name)


def _write_match_data_file(findings: dict, output_path: Path) -> Path:
    output_path.parent.mkdir(parents=True, exist_ok=True)
    output_path.write_text(
        json.dumps(findings, ensure_ascii=False, indent=2) + "\n",
        encoding="utf-8",
    )
    return output_path


def _run_vod_gameplay_for_replay(
    video_path: Path,
    match_data_path: Path,
    interval: int,
    no_open: bool,
    adaptive: bool = False,
    max_screenshots: int = 24,
    keep_screenshots: bool = False,
    speed: float = 1.0,
) -> None:
    from lol_vod_analyzer.main import analyze as vod_analyze

    vod_analyze(
        source=str(video_path),
        mode="gameplay",
        no_open=no_open,
        interval=interval,
        match_data=str(match_data_path),
        adaptive=adaptive,
        max_screenshots=max_screenshots,
        keep_screenshots=keep_screenshots,
        speed=speed,
    )


def _format_match_label(match_data: dict) -> str:
    champion = match_data.get("champion", "Unknown")
    role = match_data.get("role", "Unknown")
    queue_type = match_data.get("queue_type", "Unknown")
    timestamp_ms = match_data.get("timestamp_ms")

    if isinstance(timestamp_ms, int):
        played_at = datetime.fromtimestamp(timestamp_ms / 1000).strftime("%Y-%m-%d %H:%M")
        return f"{champion} / {role} / {queue_type} / {played_at}"
    return f"{champion} / {role} / {queue_type}"


@app.command()
def review(
    riot_id: str | None = typer.Argument(None, help="Riot ID（例: SummonerName#JP1）省略時は .env の DEFAULT_RIOT_ID"),
    count: int | None = typer.Option(None, help="取得する試合数"),
    ranked_only: bool = typer.Option(False, "--ranked-only", help="ランク戦のみ"),
    no_open: bool = typer.Option(False, "--no-open", help="ブラウザを開かない"),
    no_persist: bool = typer.Option(False, "--no-persist", help="DuckDB への自動 sync を行わない"),
) -> None:
    """試合データを分析してレポートを生成します。

    例:
    `uv run lol-tools review "SummonerName#JP1"`
    `uv run lol-tools review --count 1 --no-open`
    `uv run lol-tools doctor`
    """
    _load_env()

    from lol_review.cli import report as _click_report

    # Build Click-compatible args
    args: list[str] = []
    if riot_id is not None:
        args.append(riot_id)
    if count is not None:
        args.extend(["--count", str(count)])
    if ranked_only:
        args.append("--ranked-only")
    if no_open:
        args.append("--no-open")

    _click_report.main(args, standalone_mode=False)

    if not no_persist:
        try:
            from lol_dashboard.cli import (
                _DB_PATH,
                _OUTPUT_DIR,
                _ensure_db_dir,
                _write_target_summoner_sql,
            )
            from lol_dashboard.persist import sync_latest
            _ensure_db_dir()
            _write_target_summoner_sql()
            sync_latest(_DB_PATH, _OUTPUT_DIR)
        except Exception as e:
            console.print(f"[yellow]Warning:[/] dashboard sync をスキップしました: {e}")


@app.command()
def advise(
    riot_id: str | None = typer.Argument(None, help="Riot ID（例: SummonerName#JP1）省略時は .env の DEFAULT_RIOT_ID"),
    count: int | None = typer.Option(None, help="取得する試合数"),
    no_fetch: bool = typer.Option(False, "--no-fetch", help="review を実行せず、既存の latest_findings.json を使う"),
    model: str | None = typer.Option(None, "--model", help="使用するモデル（省略時は LOL_TOOLS_CHATGPT_MODEL、なければ gpt-5.6-luna）"),
    dry_run: bool = typer.Option(False, "--dry-run", help="LLM を呼ばず、LLM に渡す入力を表示する"),
) -> None:
    """ChatGPT プランを使って、試合データから改善アドバイスを生成します。

    事前に `uv run lol-tools auth chatgpt login` が必要です（`--dry-run` を除く）。

    例:
    `uv run lol-tools advise`
    `uv run lol-tools advise --no-fetch --dry-run`
    """
    from lol_coach.errors import CoachError
    from lol_tools import coach

    _load_env()
    if not no_fetch:
        review(riot_id=riot_id, count=count, ranked_only=False, no_open=True, no_persist=False)

    findings_path = _latest_findings_path()
    if not findings_path.exists():
        console.print(f"[red]Error:[/] {findings_path} がありません。先に `uv run lol-tools review` を実行してください。")
        raise typer.Exit(1)

    summoner = riot_id or os.environ.get("DEFAULT_RIOT_ID") or None
    input_text = coach.build_advice_input(findings_path, summoner)
    if dry_run:
        from lol_coach.advise import load_instructions

        print(load_instructions())
        print("\n---- input ----")
        print(input_text)
        return

    try:
        path = coach.run_llm_advice(input_text, output_dir=findings_path.parent, model=model)
    except CoachError as e:
        from rich.markup import escape

        console.print(f"[red]Error:[/] {escape(str(e))}")
        raise typer.Exit(1) from None
    console.print(f"[green]保存しました:[/] {path}")
    console.print("練習プランを更新するには: `uv run lol-tools practice generate`")


@app.command("export-match-data")
def export_match_data(
    input_path: Path = typer.Option(
        _latest_findings_path(),
        "--input",
        exists=True,
        dir_okay=False,
        help="入力となる lol_review findings JSON",
    ),
    match_index: int = typer.Option(
        0,
        "--match-index",
        min=0,
        help="何番目の試合を出力するか。0 が最新",
    ),
    output: Path | None = typer.Option(
        None,
        "--output",
        dir_okay=False,
        help="出力先 JSON。省略時は lol_review/output に timestamp 付きで保存",
    ),
) -> None:
    """動画分析向けの単一試合 match-data JSON を出力します。"""
    findings = json.loads(input_path.read_text(encoding="utf-8"))
    selected_findings = _build_selected_match_findings(findings, match_index)
    selected_match = selected_findings["matches"][0]

    if output is None:
        timestamp = datetime.now().strftime("%Y%m%d_%H%M%S")
        output = REPO_ROOT / "packages" / "lol_review" / "output" / f"match_data_{timestamp}.json"

    saved_path = _write_match_data_file(selected_findings, output)
    console.print(f"出力した試合: {_format_match_label(selected_match)}")
    console.print(f"[green]単一試合 match-data を保存[/]: {saved_path}")


@replay_app.command("analyze")
def replay_analyze(
    video_path: Path = typer.Argument(..., exists=True, dir_okay=False, help="自分のリプレイ録画ファイル"),
    riot_id: str | None = typer.Option(None, "--riot-id", help="Riot ID（省略時は .env の DEFAULT_RIOT_ID）"),
    review_count: int = typer.Option(5, "--review-count", min=1, help="直近何試合を候補として取得するか"),
    match_index: int = typer.Option(0, "--match-index", min=0, help="候補のうち何番目の試合を使うか。0 が最新"),
    interval: int = typer.Option(5, min=1, help="スクリーンショット間隔（秒）"),
    adaptive: bool = typer.Option(False, "--adaptive", help="シーン変化量に基づく適応的スクリーンショット抽出"),
    max_screenshots: int = typer.Option(24, "--max-screenshots", min=1, help="分析に使うスクリーンショットの上限"),
    keep_screenshots: bool = typer.Option(False, "--keep-screenshots", help="抽出したスクリーンショットを分析後も保持する"),
    speed: float = typer.Option(1.0, "--speed", min=0.25, max=8.0, help="リプレイの再生速度（例: 2倍速なら 2.0）"),
    no_open: bool = typer.Option(False, "--no-open", help="ブラウザを開かない"),
) -> None:
    """自分のリプレイ動画を試合データ付きで分析します。

    例:
    `uv run lol-tools replay analyze ~/Desktop/replay.mov`
    `uv run lol-tools replay analyze ~/Desktop/replay.mov --review-count 5 --match-index 2`
    """
    resolved_riot_id = _resolve_default_riot_id(riot_id)
    console.print(f"[bold]Replay Analyze[/] {video_path}")
    console.print(f"試合候補を取得中: {resolved_riot_id}（直近 {review_count} 件）")

    findings_path = _run_review_for_replay(resolved_riot_id, review_count)
    findings = json.loads(findings_path.read_text(encoding="utf-8"))
    selected_findings = _build_selected_match_findings(findings, match_index)
    selected_match = selected_findings["matches"][0]

    console.print(f"選択した試合: {_format_match_label(selected_match)}")

    temp_match_data_path = _write_selected_match_data(selected_findings)
    try:
        _run_vod_gameplay_for_replay(
            video_path=video_path,
            match_data_path=temp_match_data_path,
            interval=interval,
            no_open=no_open,
            adaptive=adaptive,
            max_screenshots=max_screenshots,
            keep_screenshots=keep_screenshots,
            speed=speed,
        )
    finally:
        temp_match_data_path.unlink(missing_ok=True)


@app.command()
def init(
    riot_api_key: str | None = typer.Option(None, help="Riot API Key を直接設定"),
    google_api_key: str | None = typer.Option(None, help="Google API Key を直接設定"),
    default_riot_id: str | None = typer.Option(None, help="既定の Riot ID を設定"),
    default_count: int | None = typer.Option(None, min=1, help="既定の試合数を設定"),
    non_interactive: bool = typer.Option(
        False,
        "--non-interactive",
        help="未指定の値を質問せず、渡されたオプションだけで更新する",
    ),
) -> None:
    """初回セットアップ用に .env を作成・更新します。"""
    if not ENV_PATH.exists():
        if ENV_EXAMPLE_PATH.exists():
            ENV_PATH.write_text(ENV_EXAMPLE_PATH.read_text(encoding="utf-8"), encoding="utf-8")
            console.print(f"[green].env を作成しました[/]: {ENV_PATH}")
        else:
            _write_env_file(ENV_PATH, {})
            console.print(f"[green]空の .env を作成しました[/]: {ENV_PATH}")

    values = _read_env_file(ENV_PATH)
    updates: dict[str, str] = {}

    if riot_api_key is not None:
        updates["RIOT_API_KEY"] = riot_api_key
    elif not non_interactive and not values.get("RIOT_API_KEY"):
        entered = typer.prompt(
            "Riot API Key（不要なら空 Enter）",
            default="",
            show_default=False,
            hide_input=True,
        )
        if entered:
            updates["RIOT_API_KEY"] = entered

    if google_api_key is not None:
        updates["GOOGLE_API_KEY"] = google_api_key
    elif not non_interactive and not values.get("GOOGLE_API_KEY"):
        entered = typer.prompt(
            "Google API Key（不要なら空 Enter）",
            default="",
            show_default=False,
            hide_input=True,
        )
        if entered:
            updates["GOOGLE_API_KEY"] = entered

    if default_riot_id is not None:
        if default_riot_id and not _is_valid_riot_id(default_riot_id):
            raise typer.BadParameter("DEFAULT_RIOT_ID は `ゲーム名#タグライン` 形式で指定してください。")
        updates["DEFAULT_RIOT_ID"] = default_riot_id
    elif not non_interactive and not values.get("DEFAULT_RIOT_ID"):
        entered = typer.prompt(
            "DEFAULT_RIOT_ID（例: SummonerName#JP1、不要なら空 Enter）",
            default="",
            show_default=False,
        )
        if entered:
            if not _is_valid_riot_id(entered):
                raise typer.BadParameter("DEFAULT_RIOT_ID は `ゲーム名#タグライン` 形式で指定してください。")
            updates["DEFAULT_RIOT_ID"] = entered

    if default_count is not None:
        updates["DEFAULT_COUNT"] = str(default_count)
    elif not non_interactive and not values.get("DEFAULT_COUNT"):
        entered = typer.prompt("DEFAULT_COUNT", default="20", show_default=True)
        if entered:
            updates["DEFAULT_COUNT"] = entered

    merged = _upsert_env_values(ENV_PATH, updates)

    console.print("\n[bold]現在の設定[/]")
    for key in ("RIOT_API_KEY", "GOOGLE_API_KEY", "DEFAULT_RIOT_ID", "DEFAULT_COUNT"):
        value = merged.get(key, "")
        masked = value
        if key.endswith("API_KEY") and value:
            masked = f"{value[:4]}...{value[-4:]}" if len(value) > 8 else "設定済み"
        console.print(f"- {key}: {masked or '未設定'}")

    console.print("\n次の確認: `uv run lol-tools doctor`")


@app.command()
def doctor() -> None:
    """初回セットアップに必要な設定と依存を診断します。"""
    checks = _doctor_checks()
    has_review_ready = all(ok for name, ok, _ in checks if name in {".env", "RIOT_API_KEY"})
    has_google_api_key = any(ok for name, ok, _ in checks if name == "GOOGLE_API_KEY")
    has_ffprobe = any(ok for name, ok, _ in checks if name == "ffprobe")
    has_vod_ready = all(ok for name, ok, _ in checks if name in {".env", "GOOGLE_API_KEY", "ffprobe"})
    has_default_riot_id = any(ok for name, ok, _ in checks if name == "DEFAULT_RIOT_ID")

    console.print("[bold]lol-tools doctor[/]")
    for name, ok, detail in checks:
        console.print(f"- {_status_icon(ok)} {name}: {detail}")

    console.print("\n[bold]次に使うコマンド[/]")
    if has_review_ready and has_default_riot_id:
        console.print("- 試合データ分析: `uv run lol-tools review`")
    else:
        console.print("- 試合データ分析: `uv run lol-tools review \"SummonerName#JP1\"`")
    if has_vod_ready:
        console.print("- 動画分析: `uv run lol-tools vod analyze path/to/replay.mp4 --mode gameplay`")
    elif has_google_api_key and not has_ffprobe:
        console.print("- 動画分析: YouTube 字幕分析は使えます。ローカル動画分析には `ffprobe` が必要です。")
    else:
        console.print("- 動画分析の前に: `.env` に `GOOGLE_API_KEY` を設定")


@app.command()
def examples() -> None:
    """代表的な実行例を表示します。"""
    console.print("[bold]Quick Start[/]")
    console.print("uv sync")
    console.print("uv run lol-tools init")
    console.print("uv run lol-tools doctor")
    console.print("\n[bold]Match Review[/]")
    console.print('uv run lol-tools review "SummonerName#JP1"')
    console.print("uv run lol-tools review --count 1 --no-open")
    console.print("\n[bold]Advice (ChatGPT plan)[/]")
    console.print("uv run lol-tools auth chatgpt login")
    console.print("uv run lol-tools advise")
    console.print("\n[bold]Replay Analysis[/]")
    console.print("uv run lol-tools replay analyze path/to/replay.mp4")
    console.print("uv run lol-tools replay analyze path/to/replay.mp4 --review-count 5 --match-index 2")
    console.print("\n[bold]Export Match Data[/]")
    console.print("uv run lol-tools export-match-data --match-index 1")
    console.print("\n[bold]VOD Analysis: Commentary[/]")
    console.print("uv run lol-tools vod analyze 'https://youtube.com/watch?v=...' --mode commentary")
    console.print("\n[bold]VOD Analysis: Gameplay[/]")
    console.print("uv run lol-tools vod analyze path/to/replay.mp4 --mode gameplay --interval 5")
    console.print("uv run lol-tools vod analyze path/to/replay.mp4 --mode gameplay --interval 5 --match-data packages/lol_review/output/match_data_YYYYMMDD_HHMMSS.json")


if __name__ == "__main__":
    app()
