import { useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getVersion } from "@tauri-apps/api/app";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  ArrowRight,
  ChevronDown,
  Globe,
  Star,
  Link2,
  Megaphone,
  Monitor,
  MonitorPlay,
  Palette,
  ScanLine,
  Radio,
  RefreshCw,
  Search,
  Share2,
  Shield,
  SlidersHorizontal,
  Square,
  Wifi,
  Users,
  X,
} from "lucide-react";
import "./App.css";
import { HostingDashboard, type GuestPermissions } from "./components/HostingDashboard";
import { HostSetup } from "./components/HostSetup";
import { AccountPanel } from "./components/AccountPanel";
import { INSTALL_NOTE, UpdateButton, UpdatePanel, type AppUpdate } from "./components/UpdatePanel";
import { SettingsModal, type SettingsTab } from "./components/SettingsModal";
import { SavedConnectionsPanel } from "./components/SavedConnectionsPanel";
import { QrScanner } from "./components/QrScanner";
import { StreamViewer } from "./components/StreamViewer";
import { TitleBar } from "./components/TitleBar";
import { FirstRun } from "./components/FirstRun";
import { AppearanceStudio } from "./components/AppearanceStudio";
import { FriendsPage } from "./components/FriendsPage";
import { AdminConsole } from "./components/AdminConsole";
import { StreamPreview } from "./components/StreamPreview";
import { measureRefreshHz, recommendPreset, type EncoderGpu, type Recommendation } from "./config/recommend";
import { loadLocalAvatar, saveLocalAvatar } from "./lib/avatar";
import { copyDiagnostics } from "./lib/diagnostics";
import {
  BASE_THEMES,
  PRESETS,
  applyAppearance,
  loadAppearance,
  loadWallpaper,
  paletteFromPixels,
  samplePixels,
  saveAppearance,
  saveWallpaper,
  type Appearance,
} from "./lib/appearance";
import { declineKnock, grantKnock, type Knock, type MyComputer } from "./lib/friends";
import { useFriends } from "./lib/useFriends";
import { MAX_STREAM_BITRATE_MBPS, STREAM_FRAMERATES, parseConfig, useVmaXConfig } from "./config/defaults";
import type {
  AccountDevice,
  DiscoveredHost,
  HardwareTelemetry,
  LocalRelayStatus,
  NetworkTelemetry,
  PacketLogEntry,
  RelayRoom,
  SavedConnections,
  SavedConnectionUpdate,
  SavedDevice,
  SyncStatus,
  VmaXConfig,
} from "./types";

const EMPTY_TELEMETRY: NetworkTelemetry = {
  role: null,
  phase: "idle",
  room_code: null,
  invite_uri: null,
  local_udp_addr: null,
  public_reflexive_addr: null,
  active_peer_addr: null,
  relayed: false,
  saved_session: false,
  peer_savable: false,
  cert_fingerprint: null,
  rtt_ms: 0,
  min_rtt_ms: 0,
  packet_loss_pct: 0,
  target_bitrate_bps: 0,
  congestion_state: "stable",
  video_frames_tx: 0,
  video_frames_rx: 0,
  video_frames_dropped: 0,
  fec_recovered_shards: 0,
  audio_packets_tx: 0,
  audio_packets_rx: 0,
  input_events_tx: 0,
  input_events_rx: 0,
  last_error: null,
};

const IDLE_HARDWARE: HardwareTelemetry = {
  nvencLoadPct: 0,
  vramUsedGb: 0,
  vramTotalGb: 0,
  cpuLoadPct: 0,
  encodeLatencyMs: 0,
  decodeLatencyMs: 0,
  fps: 0,
};

type AppView = "lobby" | "hosting" | "streaming";

const DEFAULT_SIGNALING_URL = "ws://127.0.0.1:8787";
const SIGNALING_STORAGE_KEY = "vmax.signaling-url";
const EMPTY_SAVED: SavedConnections = { networks: [], devices: [], autoHostEndpoint: null };

function savedSignalingUrl(): string {
  try {
    return localStorage.getItem(SIGNALING_STORAGE_KEY) || DEFAULT_SIGNALING_URL;
  } catch {
    return DEFAULT_SIGNALING_URL;
  }
}

/** A hosting device refreshes its entry every 5 minutes; older ones are treated as offline. */
const DEVICE_STALE_SECONDS = 15 * 60;

function deviceReady(device: AccountDevice): boolean {
  return !!device.invite && Date.now() / 1000 - device.updated < DEVICE_STALE_SECONDS;
}

/** Settings as stored in the account. The TURN login is left out: it syncs encrypted with the Sync PIN. */
function cloudSettingsJson(config: VmaXConfig): string {
  return JSON.stringify({ ...config, network: { ...config.network, turnServer: "", turnUsername: "", turnPassword: "" } });
}

function storedFlag(key: string): boolean {
  try { return localStorage.getItem(key) === "1"; } catch { return false; }
}

function storeFlag(key: string, on: boolean) {
  try { localStorage.setItem(key, on ? "1" : "0"); } catch { /* Keeps working for this session. */ }
}

/** Stable random id for this install; names this device in the account's device list. */
function deviceId(): string {
  try {
    const existing = localStorage.getItem("vmax.deviceId");
    if (existing && /^[A-Za-z0-9]{8,40}$/.test(existing)) return existing;
    const bytes = crypto.getRandomValues(new Uint8Array(12));
    const id = Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
    localStorage.setItem("vmax.deviceId", id);
    return id;
  } catch {
    return "unsaveddevice";
  }
}

function hasTauriRuntime(): boolean {
  return (
    typeof window !== "undefined" &&
    ("__TAURI_INTERNALS__" in window || "__TAURI__" in window)
  );
}

type Page = "home" | "friends" | "sessions" | "preview" | "appearance" | "admin";

function storedPalette(): string[] | null {
  try {
    const raw: unknown = JSON.parse(localStorage.getItem("vmax.streamPalette") ?? "null");
    return Array.isArray(raw) && raw.length > 0 && raw.every((color) => typeof color === "string" && /^#[0-9a-f]{6}$/i.test(color)) ? raw : null;
  } catch {
    return null;
  }
}

export function App() {
  const isAndroid = /Android/i.test(navigator.userAgent);
  const canHost = /Windows|Linux x86_64/i.test(navigator.userAgent) && !isAndroid;
  const defaultMode = canHost ? "host" : "join";
  const canChangeStreamWindow = !isAndroid && hasTauriRuntime();
  const {
    config,
    presets,
    activePresetId,
    applyPreset,
    savePreset,
    deletePreset,
    updateVideo,
    updateAudio,
    updateNetwork,
    updateCustomization,
    resetConfig,
    replaceConfig,
    applyAutomaticConfig,
    applyLongDistanceConfig,
  } = useVmaXConfig();

  // First launch on this PC: no saved settings yet, so the best-fitting preset may be applied once.
  const [firstLaunch] = useState(() => {
    try { return !window.localStorage.getItem("vmax.config.v1") && !window.localStorage.getItem("vmax.recommended.v1"); } catch { return false; }
  });
  const [recommended, setRecommended] = useState<Recommendation | null>(null);
  const uploadMbps = config.video.hostUploadMbps;
  useEffect(() => {
    if (!canHost) return;
    let cancelled = false;
    void (async () => {
      const listed = hasTauriRuntime() ? await invoke<EncoderGpu[] | null>("list_encoder_gpus").catch(() => null) : null;
      const gpus = Array.isArray(listed) ? listed : [];
      const refreshHz = await measureRefreshHz();
      if (cancelled) return;
      setRecommended(recommendPreset({
        gpus,
        cores: navigator.hardwareConcurrency || 0,
        refreshHz,
        screenWidth: Math.round(window.screen.width * (window.devicePixelRatio || 1)),
        uploadMbps,
      }));
    })();
    return () => { cancelled = true; };
  }, [canHost, uploadMbps]);
  useEffect(() => {
    if (!firstLaunch || !recommended || !hasTauriRuntime()) return;
    try {
      if (window.localStorage.getItem("vmax.recommended.v1")) return;
      window.localStorage.setItem("vmax.recommended.v1", recommended.id);
    } catch { return; }
    applyPreset(recommended.id);
  }, [firstLaunch, recommended, applyPreset]);

  const { hapticsEnabled, hapticsIntensity } = config.customization;
  useEffect(() => {
    if (hasTauriRuntime()) {
      void invoke("set_haptics_enabled", { enabled: hapticsEnabled, intensity: hapticsIntensity }).catch(console.error);
    }
  }, [hapticsEnabled, hapticsIntensity]);

  const [view, setView] = useState<AppView>("lobby");

  // Appearance Studio: CSS variables only, so nothing re-renders the stream.
  const [appearance, setAppearanceState] = useState<Appearance>(loadAppearance);
  const [wallpaper, setWallpaperState] = useState<string | null>(loadWallpaper);
  const [streamPalette, setStreamPalette] = useState<string[] | null>(storedPalette);
  useEffect(() => { applyAppearance(appearance, wallpaper); }, [appearance, wallpaper]);
  function setAppearance(next: Appearance) {
    setAppearanceState(next);
    saveAppearance(next);
  }
  function setWallpaper(dataUrl: string | null): boolean {
    if (!saveWallpaper(dataUrl)) return false;
    setWallpaperState(dataUrl);
    return true;
  }
  const baseColor = BASE_THEMES.find((theme) => theme.id === appearance.base)?.colors.base ?? "#0b0d12";
  // Auto-Grab from the stream: one small read of the picture, never during playback frames.
  function captureStreamPalette() {
    const canvas = document.querySelector<HTMLCanvasElement>("#stream-canvas");
    if (!canvas) return;
    const pixels = samplePixels(canvas, canvas.width, canvas.height);
    const palette = pixels ? paletteFromPixels(pixels, baseColor) : [];
    if (!palette.length) return;
    setStreamPalette(palette);
    try { localStorage.setItem("vmax.streamPalette", JSON.stringify(palette)); } catch { /* Keep it for this run. */ }
  }
  useEffect(() => {
    if (!streamPalette?.length || appearance.accentMode !== "auto" || appearance.sampleFrom !== "stream") return;
    if (appearance.accent === streamPalette[0]) return;
    setAppearance({ ...appearance, accent: streamPalette[0] });
    // Only a new palette moves the accent.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [streamPalette]);
  const [windowPreference, setWindowPreference] = useState({ fullscreen: false });
  const [streamFullscreen, setStreamFullscreen] = useState(false);
  const [windowModeError, setWindowModeError] = useState<string | null>(null);
  const windowModeRequest = useRef(Promise.resolve());
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [mode, setMode] = useState<"host" | "join">(defaultMode);
  const [page, setPage] = useState<Page>("home");
  const [queuedLink, setQueuedLink] = useState<string | null>(null);
  const [settingsTab, setSettingsTab] = useState<SettingsTab>("video");
  const [favorites, setFavorites] = useState<string[]>(() => {
    try {
      const value: unknown = JSON.parse(localStorage.getItem("vmax.favorites") ?? "[]");
      return Array.isArray(value) ? value.filter((id): id is string => typeof id === "string") : [];
    } catch { return []; }
  });
  const [favoritesOnly, setFavoritesOnly] = useState(false);
  const theme = config.customization.theme;
  useEffect(() => { document.documentElement.dataset.theme = theme; }, [theme]);
  const [signalingUrl, setSignalingUrl] = useState(savedSignalingUrl);
  const [enableStun, setEnableStun] = useState(true);
  const [relayOnly, setRelayOnly] = useState(false);
  // Never stream through a relay; a viewer that can't connect directly gets an error instead.
  const [directOnly, setDirectOnly] = useState(() => storedFlag("vmax.directOnly"));
  useEffect(() => { storeFlag("vmax.directOnly", directOnly); }, [directOnly]);
  const [relayTesting, setRelayTesting] = useState(false);
  const [relayTestResult, setRelayTestResult] = useState<string | null>(null);
  const [buildVersion, setBuildVersion] = useState<string | null>(null);
  useEffect(() => {
    if (hasTauriRuntime()) void getVersion().then(setBuildVersion).catch(() => {});
  }, []);

  async function testRelay() {
    setRelayTesting(true);
    setRelayTestResult(null);
    try {
      const result = await invoke<{ elapsed_ms: number; media_forwarded: boolean }>("test_media_relay", { endpoint: signalingUrl });
      setRelayTestResult(result.media_forwarded
        ? `Packets forwarded in both directions · ${result.elapsed_ms} ms round trip from this device`
        : `Regional signaling reached in ${result.elapsed_ms} ms`);
    } catch (error) {
      setRelayTestResult(`Relay test failed. ${String(error)}`);
    } finally {
      setRelayTesting(false);
    }
  }
  const [displays, setDisplays] = useState<{ id: string; width: number; height: number; x: number; y: number }[]>([]);
  const [captureDisplay, setCaptureDisplay] = useState("");
  const [matchViewerDisplay, setMatchViewerDisplay] = useState(false);
  const [hostOnlyInput, setHostOnlyInput] = useState(() => storedFlag("vmax.hostOnlyInput"));
  const [guestControllerOnly, setGuestControllerOnly] = useState(() => storedFlag("vmax.guestControllerOnly"));
  // Automatic hosting after a restart must keep these limits.
  useEffect(() => {
    storeFlag("vmax.hostOnlyInput", hostOnlyInput);
    storeFlag("vmax.guestControllerOnly", guestControllerOnly);
  }, [hostOnlyInput, guestControllerOnly]);
  const [viewerRequest, setViewerRequest] = useState(false);
  const [guestPermissions, setGuestPermissions] = useState<GuestPermissions>({ keyboard: true, mouse: true, controller: true });
  const [displayError, setDisplayError] = useState("");

  async function refreshDisplays() {
    if (!hasTauriRuntime()) return;
    try {
      setDisplays(await invoke<typeof displays>("list_host_displays"));
      setDisplayError("");
    } catch (err) {
      setDisplayError(String(err));
    }
  }
  useEffect(() => {
    if (mode === "host" && view === "lobby") void refreshDisplays();
  }, [mode, view]);
  const [inviteInput, setInviteInput] = useState("");
  const [qrOpen, setQrOpen] = useState(false);
  const [telemetry, setTelemetry] = useState<NetworkTelemetry>(EMPTY_TELEMETRY);
  const telemetryRevision = useRef(0);
  const [hardware, setHardware] = useState<HardwareTelemetry>(IDLE_HARDWARE);
  const [relayStatus, setRelayStatus] = useState<LocalRelayStatus>({
    running: false,
    ws_url: null,
    lan_ws_url: null,
  });
  const [pingHistory, setPingHistory] = useState<number[]>([]);
  const [logs, setLogs] = useState<PacketLogEntry[]>([]);
  const [playerNotices, setPlayerNotices] = useState<{ id: number; text: string; expires: number }[]>([]);
  const [uiError, setUiError] = useState<string | null>(null);
  const [reportCopied, setReportCopied] = useState(false);
  // The error, this PC and the end of the log, ready to paste to whoever helps.
  const copyErrorReport = async (error: string) => {
    const report = hasTauriRuntime() ? await invoke<string>("error_report", { error }).catch(() => error) : error;
    setReportCopied(await copyDiagnostics(report));
  };
  const [busy, setBusy] = useState(false);
  const [saved, setSaved] = useState<SavedConnections>(EMPTY_SAVED);
  const [account, setAccount] = useState<SyncStatus | null>(null);
  const [showFirstRun, setShowFirstRun] = useState(false);
  const [alwaysAvailable, setAlwaysAvailable] = useState(() => storedFlag("vmax.alwaysAvailable"));
  // Always available: this PC's wake link, published instead of an invite while it isn't hosting.
  const [wakeLink, setWakeLink] = useState<string | null>(null);
  const [wakingDevice, setWakingDevice] = useState<string | null>(null);
  const [accountDevices, setAccountDevices] = useState<AccountDevice[]>([]);
  const [accountDevicesError, setAccountDevicesError] = useState<string | null>(null);
  const thisDevice = useRef(deviceId());
  // Set while a session runs that a wake request started: it ends when the guest leaves.
  const wakeSession = useRef<{ sawGuest: boolean; hosting?: boolean; timer?: number } | null>(null);
  const [lastFriend, setLastFriend] = useState<string | null>(null);
  const [lastJoin, setLastJoin] = useState<{ fingerprint: string } | { code: string; endpoint: string } | null>(null);
  const pendingJoin = useRef<typeof lastJoin>(null);
  // Rejoins made after a streaming client session broke; null when not armed.
  const [dropRetries, setDropRetries] = useState<number | null>(null);
  const clientPhase = useRef<string>("idle");
  const rejoinInFlight = useRef(false);
  const [friendRequests, setFriendRequests] = useState<string[]>([]);
  const [friendInboxError, setFriendInboxError] = useState<string | null>(null);
  const [friendAccess, setFriendAccess] = useState<Record<string, boolean>>({});
  const [requestedFriends, setRequestedFriends] = useState<string[]>([]);
  const [friendAction, setFriendAction] = useState<string | null>(null);
  const savedHosts = saved.devices.filter((device) => device.role === "host");
  const [friendSearch, setFriendSearch] = useState("");
  const friendQuery = friendSearch.trim().toLowerCase();
  const visibleHosts = (favoritesOnly ? savedHosts.filter((device) => favorites.includes(device.fingerprint)) : savedHosts)
    .filter((device) => !friendQuery || device.name.toLowerCase().includes(friendQuery));
  const [autoSuspended, setAutoSuspended] = useState(false);
  const [joinTab, setJoinTab] = useState<"invite" | "discover">("invite");
  const [discoveredHosts, setDiscoveredHosts] = useState<DiscoveredHost[]>([]);
  const [relayRooms, setRelayRooms] = useState<RelayRoom[]>([]);
  const [relayListNote, setRelayListNote] = useState<string | null>(null);
  const [scanError, setScanError] = useState<string | null>(null);
  const [scanning, setScanning] = useState(false);
  const pendingSavedJoin = useRef(false);
  const [automaticAttempts, setAutomaticAttempts] = useState(0);
  const stopping = useRef(false);

  const isConnected = telemetry.phase === "connected";
  const wantsFullscreen = canChangeStreamWindow && view === "streaming" && isConnected && windowPreference.fullscreen;

  useEffect(() => {
    if (isAndroid && hasTauriRuntime()) {
      void invoke("set_stream_immersive", { active: view === "streaming" && isConnected }).catch(() => {});
    }
  }, [isAndroid, view, isConnected]);

  // During Android playback MediaCodec renders into a SurfaceView composited
  // below the WebView. The page must stay transparent or the opaque lobby /
  // streaming backgrounds would cover the native picture.
  useEffect(() => {
    if (!isAndroid || !hasTauriRuntime()) return;
    const root = document.documentElement;
    root.classList.toggle("vmax-native-video", view === "streaming");
    return () => root.classList.remove("vmax-native-video");
  }, [isAndroid, view]);

  // Glass blur costs GPU time. While a stream plays here, or this PC encodes for a guest,
  // every backdrop filter is switched off so the frames come first.
  const streamingNow = view === "streaming" || (view === "hosting" && isConnected);
  useEffect(() => {
    const root = document.documentElement;
    root.classList.toggle("vmax-streaming", streamingNow);
    return () => root.classList.remove("vmax-streaming");
  }, [streamingNow]);
  useEffect(() => {
    if (view !== "streaming" || !isConnected) return;
    const timer = window.setTimeout(captureStreamPalette, 20_000);
    return () => window.clearTimeout(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [view, isConnected]);

  useEffect(() => {
    if (!canChangeStreamWindow) return;
    let superseded = false;
    windowModeRequest.current = windowModeRequest.current.then(async () => {
      if (superseded) return;
      try {
        const appWindow = getCurrentWindow();
        if (await appWindow.isFullscreen() !== wantsFullscreen) {
          await appWindow.setFullscreen(wantsFullscreen);
        }
        if (!superseded) {
          setStreamFullscreen(wantsFullscreen);
          setWindowModeError(null);
        }
      } catch {
        if (!superseded) setWindowModeError("Could not change the window mode. Try again.");
      }
    });
    return () => { superseded = true; };
  }, [canChangeStreamWindow, wantsFullscreen, windowPreference]);

  useEffect(() => {
    if (hasTauriRuntime()) {
      void invoke("set_stream_input_paused", { paused: settingsOpen }).catch(() => {});
    }
  }, [settingsOpen]);

  const isSessionActive =
    telemetry.phase !== "idle" &&
    telemetry.phase !== "disconnected" &&
    telemetry.phase !== "failed";

  // A host that only waits for viewers (Always available keeps one waiting all day) still
  // looks for updates; a viewer watching or joining does not.
  const isStreaming = isSessionActive && !(telemetry.role === "host" && telemetry.phase === "waiting_for_peer");

  // Looks for a new version at start and every 6 hours, but never while streaming.
  const [update, setUpdate] = useState<AppUpdate | null>(null);
  const [updateDismissed, setUpdateDismissed] = useState(false);
  const [updateChecking, setUpdateChecking] = useState(false);
  const [updateCheckedAt, setUpdateCheckedAt] = useState<Date | null>(null);
  const [updateError, setUpdateError] = useState<string | null>(null);
  const [autoUpdate, setAutoUpdate] = useState(() => !storedFlag("vmax.autoUpdateOff"));
  const lastUpdateCheck = useRef(-Infinity);
  async function checkForUpdate(automatic = false) {
    setUpdateChecking(true);
    setUpdateError(null);
    try {
      setUpdate(await invoke<AppUpdate | null>("check_for_update"));
      lastUpdateCheck.current = performance.now();
      setUpdateCheckedAt(new Date());
      setUpdateDismissed(false);
    } catch (error) {
      // Offline or a session started: the next automatic round tries again. Settings still
      // shows why, so a check that keeps failing (on a phone, say) can be reported.
      const message = String(error);
      if (!automatic || !message.includes("session started")) setUpdateError(message);
    } finally {
      setUpdateChecking(false);
    }
  }
  const [updateInstalling, setUpdateInstalling] = useState(false);
  async function installUpdate() {
    setUpdateInstalling(true);
    setUpdateError(null);
    try {
      setUpdate(await invoke<AppUpdate>("install_update"));
    } catch (error) {
      // The panel shows the reason and links to the download page.
      setUpdateError(String(error));
      openSettings("general");
    } finally {
      setUpdateInstalling(false);
    }
  }
  useEffect(() => setReportCopied(false), [uiError, telemetry.last_error]);
  const restartToUpdate = () => void invoke("restart_to_update").catch((error) => setUiError(String(error)));
  useEffect(() => {
    if (!hasTauriRuntime() || import.meta.env.DEV || isStreaming || !autoUpdate) return;
    const check = () => {
      if (performance.now() - lastUpdateCheck.current >= 6 * 60 * 60_000) void checkForUpdate(true);
    };
    const first = window.setTimeout(check, 10_000);
    const timer = window.setInterval(check, 30 * 60_000);
    return () => { window.clearTimeout(first); window.clearInterval(timer); };
  }, [isStreaming, autoUpdate]);

  useEffect(() => {
    if (!canHost || !hasTauriRuntime() || !saved.devices.some((friend) => friend.role === "client")) return;
    let active = true;
    let pending = false;
    const refresh = async () => {
      if (pending) return;
      pending = true;
      try {
        const inbox = await invoke<{ requests: string[]; error: string | null }>("friend_inbox");
        if (active) {
          // A new list with the same requests would redraw the whole app, stream included.
          setFriendRequests((previous) => previous.length === inbox.requests.length
            && previous.every((request, index) => request === inbox.requests[index]) ? previous : inbox.requests);
          setFriendInboxError(inbox.error);
        }
      } catch (error) {
        if (active) setFriendInboxError(String(error));
      } finally {
        pending = false;
      }
    };
    if (!isStreaming) void refresh();
    // Each check opens a new connection to the relay; during a stream once a minute is enough.
    const timer = window.setInterval(refresh, isStreaming ? 60_000 : 10_000);
    return () => { active = false; window.clearInterval(timer); };
  }, [canHost, saved, isStreaming]);

  useEffect(() => {
    if (!hasTauriRuntime() || view !== "lobby"
      || (page !== "friends" && !(isAndroid && page === "home") && !settingsOpen && requestedFriends.length === 0)) return;
    let active = true;
    let pending = false;
    const refresh = async () => {
      if (pending || document.hidden) return;
      pending = true;
      const results = await Promise.all(saved.devices.filter((friend) => friend.role === "host").map(async (friend) => {
        try {
          return [friend.fingerprint, await invoke<boolean>("friend_access", { fingerprint: friend.fingerprint, request: false })] as const;
        } catch {
          return [friend.fingerprint, null] as const;
        }
      }));
      if (active) {
        const next = Object.fromEntries(results.filter((entry) => entry[1] !== null)) as Record<string, boolean>;
        setFriendAccess((previous) => Object.keys(previous).length === Object.keys(next).length
          && Object.entries(next).every(([id, access]) => previous[id] === access) ? previous : next);
      }
      pending = false;
    };
    void refresh();
    const timer = window.setInterval(refresh, 10_000);
    return () => { active = false; window.clearInterval(timer); };
  }, [saved, page, view, isAndroid, settingsOpen, requestedFriends.length]);

  useEffect(() => {
    if (hasTauriRuntime()) {
      void invoke<SavedConnections>("get_saved_connections").then(setSaved).catch((error) => setUiError(String(error)));
    }
  }, []);

  useEffect(() => {
    if (!hasTauriRuntime()) {
      return;
    }

    let nextNotice = 0;
    const unlistenPresence = listen<{ slot: number; joined: boolean }>("vmax://player-presence", ({ payload }) => {
      const notice = {
        id: nextNotice++,
        text: `Player ${payload.slot + 1} ${payload.joined ? "joined" : "left"}`,
        expires: Date.now() + 4_000,
      };
      setPlayerNotices((previous) => [...previous.slice(-7), notice]);
      if (!payload.joined && payload.slot === 0) setViewerRequest(false);
    });
    const unlistenJoin = listen("vmax://join-request", () => setViewerRequest(true));

    const unlistenTel = listen<NetworkTelemetry>("vmax://telemetry", (event) => {
      if (stopping.current) return;
      telemetryRevision.current += 1;
      setTelemetry(event.payload);
      if (event.payload.role === "client") {
        // Only a stream that was up and then broke is rejoined; a clean host stop arrives as "disconnected".
        if (event.payload.phase === "failed" && clientPhase.current === "connected") setDropRetries(0);
        else if (event.payload.phase === "connected") setDropRetries(null);
        clientPhase.current = event.payload.phase;
      }
      if (event.payload.phase === "connected") {
        if (event.payload.role === "client" && pendingJoin.current) setLastJoin(pendingJoin.current);
        setAutomaticAttempts(0);
        if (pendingSavedJoin.current && event.payload.role === "client" && event.payload.saved_session) {
          pendingSavedJoin.current = false;
          setRequestedFriends([]);
          setView("streaming");
        }
        setPingHistory((prev) => [...prev.slice(-23), event.payload.rtt_ms]);
      } else if (
        event.payload.phase === "idle" ||
        event.payload.phase === "disconnected"
      ) {
        setPingHistory([]);
      }
      if (event.payload.last_error && event.payload.phase === "failed") {
        setUiError(event.payload.last_error);
      }
      if (
        event.payload.role === "client" &&
        (event.payload.phase === "disconnected" || event.payload.phase === "failed")
      ) {
        pendingSavedJoin.current = false;
        setHardware(IDLE_HARDWARE);
        setView("lobby");
        void invoke("stop_session").catch(() => {});
      }
    });
    const revision = telemetryRevision.current;
    void unlistenTel.then(() => invoke<NetworkTelemetry>("get_network_snapshot"))
      .then((snapshot) => {
        if (revision === telemetryRevision.current) setTelemetry(snapshot);
      })
      .catch(() => {});

    const unlistenHw = listen<HardwareTelemetry>(
      "vmax://hardware-telemetry",
      (event) => {
        setHardware(event.payload);
      },
    );

    const unlistenLog = listen<PacketLogEntry>("vmax://packet-log", (event) => {
      setLogs((prev) => [event.payload, ...prev].slice(0, 40));
    });

    const unlistenRelay = listen<LocalRelayStatus>("vmax://relay-status", (event) => {
      setRelayStatus(event.payload);
      if (event.payload.running && event.payload.ws_url) {
        setSignalingUrl((cur) =>
          cur.includes("127.0.0.1") || cur.includes("localhost")
            ? (event.payload.ws_url ?? cur)
            : cur,
        );
      }
    });

    return () => {
      unlistenPresence.then((f) => f()).catch(() => {});
      unlistenJoin.then((f) => f()).catch(() => {});
      unlistenTel.then((f) => f()).catch(() => {});
      unlistenHw.then((f) => f()).catch(() => {});
      unlistenLog.then((f) => f()).catch(() => {});
      unlistenRelay.then((f) => f()).catch(() => {});
    };
  }, []);

  const nextNoticeExpiry = playerNotices[0]?.expires;
  useEffect(() => {
    if (nextNoticeExpiry === undefined) return;
    const timer = window.setTimeout(() => {
      const now = Date.now();
      setPlayerNotices((previous) => previous.filter(({ expires }) => expires > now));
    }, Math.max(0, nextNoticeExpiry - Date.now()));
    return () => window.clearTimeout(timer);
  }, [nextNoticeExpiry]);

  const livePingMs = isConnected ? telemetry.rtt_ms : 0;

  const sparklineSamples =
    pingHistory.length >= 2
      ? pingHistory
      : pingHistory.length === 1
        ? [pingHistory[0], pingHistory[0]]
        : [0, 0];

  const useRelayOnly = mode === "host" && relayOnly;

  async function handleToggleRelay() {
    setUiError(null);
    if (!hasTauriRuntime()) {
      setUiError("The local relay only runs in the VmaX desktop app.");
      return;
    }
    try {
      const next = await invoke<LocalRelayStatus>("toggle_local_signaling", {
        enable: !relayStatus.running,
      });
      setRelayStatus(next);
      if (next.running && next.ws_url) {
        setSignalingUrl(next.ws_url);
      }
    } catch (err) {
      setUiError(String(err));
    }
  }

  function buildStartSessionParams(endpoint = signalingUrl) {
    return {
      signaling_url: endpoint.trim() || DEFAULT_SIGNALING_URL,
      enable_stun: enableStun,
      turn_server: config.network.turnServer ?? "",
      turn_username: config.network.turnUsername ?? "",
      turn_password: config.network.turnPassword ?? "",
      max_bitrate_mbps: config.video.bitrateMbps,
      host_upload_mbps: config.video.hostUploadMbps,
      strict_quality: config.video.strictQuality,
      protocol: config.network.protocol,
      resolution: config.video.resolution,
      framerate: config.video.framerate,
      frame_pacing: config.video.framePacing,
      sharpness: config.video.sharpness,
      upscaling: config.video.upscaling,
      lock_resolution: config.video.lockResolution,
      constant_fps: config.video.constantFps,
      unlimited_bitrate: config.video.unlimitedBitrate,
      nvenc: config.video.nvenc,
      jitter_window_ms: config.network.packetWindowMs,
      encoder: config.video.encoder,
      encoder_gpu: config.video.encoderGpu,
      codec: config.video.codec,
      chroma: config.video.chroma,
      ai_noise_suppression: config.audio.aiNoiseSuppression,
      stream_computer_audio: config.audio.streamComputerAudio,
      audio_output_id: config.audio.outputDeviceId || null,
      capture_display: captureDisplay || null,
      match_viewer_display: !!captureDisplay && matchViewerDisplay,
      host_only_input: hostOnlyInput,
      direct_only: directOnly,
      guest_controller_only: guestControllerOnly,
      audio_process_id: config.audio.gameOnly ? Number(config.audio.gamePid) : null,
      exclude_discord_audio: config.audio.excludeDiscord,
      audio_bitrate_kbps: config.audio.bitrateKbps,
      fec_redundancy_pct: config.network.fecRedundancyPct,
      hardware_cursor: config.network.hardwareCursor,
      custom_relay_url: config.network.customRelayUrl.trim(),
      pause_cloudflare_at_limit: config.network.pauseCloudflareAtLimit,
    };
  }


  async function handleStartHost(savedEndpoint?: string, automatic = false) {
    setUiError(null);
    if (config.audio.streamComputerAudio && config.audio.gameOnly && !config.audio.excludeDiscord
      && (!/^[1-9]\d{0,9}$/.test(config.audio.gamePid) || Number(config.audio.gamePid) > 0xffffffff)) {
      setUiError("Enter your game's process ID in Settings → Network & Audio, or turn off computer audio.");
      return;
    }
    if (!hasTauriRuntime()) {
      setUiError("Hosting only works in the VmaX desktop app.");
      return;
    }

    if (!automatic) setAutoSuspended(true);
    setDropRetries(null);
    setBusy(true);
    if (savedEndpoint) setView("hosting");
    const revision = telemetryRevision.current;
    try {
      let endpoint = savedEndpoint;
      const auto = !endpoint && config.network.protocol === "auto";
      if (!endpoint && !auto) {
        endpoint = await invoke<string>("prepare_internet", {
          preferredRelay: /^wss:\/\//i.test(signalingUrl.trim()) ? signalingUrl.trim() : null,
          additionalRelays: saved.networks.map((network) => network.endpoint),
        }).catch(() => DEFAULT_SIGNALING_URL);
      }
      const params = buildStartSessionParams(endpoint);
      setGuestPermissions({ keyboard: !guestControllerOnly, mouse: !guestControllerOnly, controller: true });
      const snap = await invoke<NetworkTelemetry>("start_host_session", {
        params: {
          ...params,
          relay_only: relayOnly && (auto || /^wss:\/\//i.test(params.signaling_url)),
          direct_only: directOnly && !relayOnly,
        },
        savedOnly: !!savedEndpoint,
      });
      if (revision === telemetryRevision.current) {
        setTelemetry(snap);
        if (savedEndpoint && (snap.phase === "failed" || snap.phase === "disconnected")) {
          setView("lobby");
          void invoke("stop_session").catch(() => {});
        }
      }
      if (!savedEndpoint) setView("hosting");
    } catch (err) {
      setUiError(String(err));
      setView("lobby");
    } finally {
      setBusy(false);
    }
  }

  async function handleJoin(device?: SavedDevice, automatic = false, override?: { code?: string; endpoint?: string }) {
    setUiError(null);
    // A friend join shows my friend name to the host; every other join uses the usual name.
    const asFriend = friendJoin.current;
    friendJoin.current = false;
    if (!asFriend && hasTauriRuntime()) await invoke("set_viewer_label", { label: null }).catch(() => {});
    const trimmed = (override?.code ?? inviteInput).trim();
    if (!device && !trimmed) {
      setUiError("Paste a VmaX invite URI or room code to join.");
      return;
    }
    if (!device && trimmed.startsWith("vmax://join/cloud/")) {
      setUiError("This is an old account link. Ask the host for their VmaX invite link or QR code.");
      return;
    }
    if (!hasTauriRuntime()) {
      setUiError("Joining only works in the VmaX desktop app.");
      return;
    }

    if (!automatic) {
      setAutoSuspended(!device?.automatic);
      setAutomaticAttempts(0);
      if (!rejoinInFlight.current) setDropRetries(null);
    }
    setBusy(true);
    pendingSavedJoin.current = !!device;
    if (device) {
      setLastFriend(device.fingerprint);
      setPage("friends");
      setMode("join");
    } else {
      setView("streaming");
    }
    const revision = telemetryRevision.current;
    try {
      const paramsEndpoint = override?.endpoint ?? device?.endpoint ?? signalingUrl;
      const route = trimmed;
      pendingJoin.current = device ? { fingerprint: device.fingerprint } : { code: trimmed, endpoint: paramsEndpoint };
      const snap = await invoke<NetworkTelemetry>("join_session", {
        inviteInput: device ? "" : route,
        savedHost: device?.fingerprint,
        params: buildStartSessionParams(paramsEndpoint),
      });
      if (revision === telemetryRevision.current) {
        setTelemetry(snap);
        if (snap.phase === "connected" && pendingJoin.current) setLastJoin(pendingJoin.current);
        if (device && snap.phase === "connected") {
          pendingSavedJoin.current = false;
          setRequestedFriends([]);
          setView("streaming");
        }
        if (snap.phase === "failed" || snap.phase === "disconnected") {
          pendingSavedJoin.current = false;
          setView("lobby");
          void invoke("stop_session").catch(() => {});
        }
      }
    } catch (err) {
      pendingSavedJoin.current = false;
      setUiError(String(err));
      setView("lobby");
    } finally {
      setBusy(false);
    }
  }

  useEffect(() => {
    if (!hasTauriRuntime()) return;
    let current = true;
    const load = () => void invoke<string | null>("take_deep_link")
      .then((link) => { if (current && link) setQueuedLink(link); }).catch(() => {});
    const unlisten = listen("vmax://deep-link-ready", load);
    load();
    return () => { current = false; void unlisten.then((stop) => stop()).catch(() => {}); };
  }, []);

  useEffect(() => {
    if (!queuedLink || busy || isSessionActive) return;
    const link = queuedLink;
    setQueuedLink(null);
    setPage("home");
    setMode("join");
    setJoinTab("invite");
    setInviteInput(link);
    void handleJoin(undefined, false, { code: link });
  }, [queuedLink, busy, isSessionActive]);

  function rejoinLastStream() {
    if (!lastJoin || busy || isSessionActive) return;
    if ("fingerprint" in lastJoin) {
      const host = saved.devices.find((device) => device.role === "host" && device.fingerprint === lastJoin.fingerprint);
      if (host) void handleJoin(host);
      return;
    }
    setPage("home");
    setMode("join");
    setJoinTab("invite");
    setInviteInput(lastJoin.code);
    void handleJoin(undefined, false, lastJoin);
  }

  async function requestFriendAccess(friend: SavedDevice) {
    setFriendAction(friend.fingerprint);
    setUiError(null);
    try {
      const approved = await invoke<boolean>("friend_access", { fingerprint: friend.fingerprint, request: true });
      setFriendAccess((previous) => ({ ...previous, [friend.fingerprint]: approved }));
      if (approved) await handleJoin(friend);
      else setRequestedFriends((previous) => [...new Set([...previous, friend.fingerprint])]);
    } catch (error) {
      setUiError(String(error));
    } finally {
      setFriendAction(null);
    }
  }

  async function resolveFriendRequest(fingerprint: string, accept: boolean) {
    setFriendAction(fingerprint);
    setFriendInboxError(null);
    try {
      if (accept) {
        await updateSavedConnections({ kind: "accept_friend_request", fingerprint });
        setSettingsOpen(false);
      } else {
        await invoke("dismiss_friend_request", { fingerprint });
      }
      setFriendRequests((previous) => previous.filter((request) => request !== fingerprint));
    } catch (error) {
      setFriendInboxError(String(error));
    } finally {
      setFriendAction(null);
    }
  }

  async function handleStop(keepApprovedHosting = false) {
    if (stopping.current) return;
    stopping.current = true;
    if (view === "streaming" && isConnected) captureStreamPalette();
    setRequestedFriends([]);
    setAutoSuspended(!keepApprovedHosting);
    setDropRetries(null);
    pendingSavedJoin.current = false;
    pendingJoin.current = null;
    telemetryRevision.current += 1;
    setBusy(true);
    setUiError(null);
    setView("lobby");
    try {
      if (hasTauriRuntime()) {
        await invoke("stop_session").catch(() => {});
      }
      setTelemetry(EMPTY_TELEMETRY);
      setHardware(IDLE_HARDWARE);
      setPingHistory([]);
    } finally {
      stopping.current = false;
      setBusy(false);
    }
  }

  function chooseSignalingUrl(endpoint: string) {
    setSignalingUrl(endpoint);
    try {
      localStorage.setItem(SIGNALING_STORAGE_KEY, endpoint.trim());
    } catch {
      // This session can still use the selected endpoint.
    }
  }

  /** Scans the local network for hosting peers and lists rooms on the selected relay. */
  async function runDiscoveryScan() {
    if (!hasTauriRuntime() || scanning || isSessionActive || busy) return;
    setScanning(true);
    setScanError(null);
    try {
      const endpoint = signalingUrl.trim() || DEFAULT_SIGNALING_URL;
      const [lan, relay] = await Promise.allSettled([
        invoke<DiscoveredHost[]>("scan_lan_hosts"),
        invoke<RelayRoom[]>("list_relay_rooms", { endpoint }),
      ]);
      if (lan.status === "fulfilled") {
        setDiscoveredHosts(lan.value);
      } else {
        setScanError(String(lan.reason));
      }
      if (relay.status === "fulfilled") {
        setRelayRooms(relay.value);
        setRelayListNote(null);
      } else {
        setRelayRooms([]);
        setRelayListNote(`${endpoint} is not answering room listings.`);
      }
    } finally {
      setScanning(false);
    }
  }

  async function refreshAccount() {
    if (!hasTauriRuntime()) return;
    try {
      const status = await invoke<SyncStatus>("sync_status");
      setAccount(status);
      return status;
    } catch {
      setAccount(null);
    }
  }

  // First launch: offer Google sign-in, or skip. Shown once.
  useEffect(() => {
    void refreshAccount().then((status) => {
      if (status?.configured && !status.signed_in && !storedFlag("vmax.firstRunDone")) setShowFirstRun(true);
    });
  }, []);
  const signedIn = !!account?.signed_in;
  const otherDevices = accountDevices.filter((device) => device.id !== thisDevice.current);
  const hostInvite = telemetry.role === "host" ? telemetry.invite_uri : null;

  // Friends (Parsec-style): this PC as friends see it, their computers, and knocks.
  const friendJoin = useRef(false);
  const thisComputerName = accountDevices.find((device) => device.id === thisDevice.current)?.name
    ?? (/Windows/i.test(navigator.userAgent) ? "Windows PC" : "Linux PC");
  const hostingNow = telemetry.role === "host" && isSessionActive;
  const activePlayers = telemetry.active_players ?? telemetry.guests?.length ?? 0;
  const myComputer = useMemo<MyComputer | null>(() => canHost ? {
    id: thisDevice.current,
    name: thisComputerName,
    platform: /Windows/i.test(navigator.userAgent) ? "windows" : "linux",
    hosting: hostingNow,
    players: hostingNow ? activePlayers : 0,
    invite: hostInvite ?? wakeLink,
  } : null, [canHost, thisComputerName, hostingNow, activePlayers, hostInvite, wakeLink]);
  const friendsState = useFriends({
    signedIn,
    email: account?.email ?? null,
    canHost,
    computer: myComputer,
    visible: page === "friends" && view === "lobby",
    guests: telemetry.role === "host" ? telemetry.guests : undefined,
  });
  const [localAvatar, setLocalAvatar] = useState<string | null>(() => loadLocalAvatar());
  useEffect(() => {
    setLocalAvatar(loadLocalAvatar(friendsState.profile?.uid));
  }, [friendsState.profile?.uid]);
  function handleAvatarChange(next: string | null) {
    setLocalAvatar(next);
    saveLocalAvatar(next, friendsState.profile?.uid);
  }
  const [dismissedAnnAt, setDismissedAnnAt] = useState<number | null>(() => {
    try {
      const saved = Number(localStorage.getItem("vmax.dismissedAnnouncement") ?? "");
      return Number.isFinite(saved) && saved > 0 ? saved : null;
    } catch { return null; }
  });
  useEffect(() => {
    if (page === "admin" && (!signedIn || !friendsState.isAdmin)) {
      setPage("home");
    }
  }, [page, signedIn, friendsState.isAdmin]);
  const pendingGrant = useRef<Knock | null>(null);
  async function allowKnock(request: Knock) {
    const me = friendsState.profile;
    if (!me) return;
    friendsState.setKnocks((previous) => previous.filter((item) => item.friendUid !== request.friendUid));
    if (hostInvite) {
      await grantKnock(me, request, hostInvite).catch((error) => setUiError(`Could not let ${request.name} in: ${String(error)}`));
      return;
    }
    // Not hosting yet: start, then hand the invite over once it exists.
    pendingGrant.current = request;
    await handleStartHost();
  }
  useEffect(() => {
    const request = pendingGrant.current;
    const me = friendsState.profile;
    if (!request || !me || !hostInvite) return;
    pendingGrant.current = null;
    void grantKnock(me, request, hostInvite).catch((error) => setUiError(`Could not let ${request.name} in: ${String(error)}`));
  }, [hostInvite, friendsState.profile]);
  async function connectToFriend(invite: string) {
    if (hasTauriRuntime() && friendsState.profile) {
      await invoke("set_viewer_label", { label: friendsState.profile.name }).catch(() => {});
    }
    let code = invite;
    if (code.startsWith("vmax://wake")) code = await invoke<string>("wake_device", { link: code });
    friendJoin.current = true;
    await handleJoin(undefined, false, { code });
  }
  // Each page opens at its top.
  useEffect(() => { document.querySelector(".vmax-workspace-content")?.scrollTo({ top: 0 }); }, [page]);
  // Hosting always opens on the Host page, where its controls are.
  useEffect(() => { if (view === "hosting") setPage("sessions"); }, [view]);
  const sessionStatus = view === "streaming"
    ? isConnected ? "Viewing a stream" : "Connecting"
    : view === "hosting"
      ? isConnected ? `Hosting live · ${activePlayers}/4` : "Hosting · waiting"
      : "Ready";

  // A PC shares its live invite, or its wake link while idle, with the account's other devices.
  const publishedInvite = hostInvite ?? wakeLink;
  useEffect(() => {
    if (!signedIn || !canHost) return;
    const publish = () => void invoke("account_publish_device", { deviceId: thisDevice.current, invite: publishedInvite }).catch(() => {});
    const timer = window.setTimeout(publish, 500);
    // Heartbeat: other devices treat an entry older than DEVICE_STALE_SECONDS as offline.
    const heartbeat = publishedInvite ? window.setInterval(publish, 5 * 60_000) : undefined;
    return () => { window.clearTimeout(timer); window.clearInterval(heartbeat); };
  }, [signedIn, canHost, publishedInvite]);

  // Always available: listen for wake requests (no capture, no encoder) instead of hosting.
  useEffect(() => {
    if (!canHost || !hasTauriRuntime()) return;
    if (!signedIn || !alwaysAvailable) {
      setWakeLink(null);
      void invoke("wake_listen", { on: false }).catch(() => {});
      return;
    }
    let retry: number | undefined;
    let current = true;
    const start = () => void invoke<string | null>("wake_listen", { on: true })
      .then((link) => { if (current) setWakeLink(link); })
      .catch(() => { if (current) retry = window.setTimeout(start, 30_000); });
    start();
    return () => { current = false; window.clearTimeout(retry); };
  }, [canHost, signedIn, alwaysAvailable]);

  // A device asked to connect: host now. The listener replies with the invite.
  const onWakeRequest = useRef<() => void>(() => {});
  onWakeRequest.current = () => {
    if (busy || isSessionActive) return;
    const session: { sawGuest: boolean; hosting?: boolean; timer?: number } = { sawGuest: false };
    // Nobody joined (the device gave up): stop again.
    session.timer = window.setTimeout(() => { if (wakeSession.current === session && !session.sawGuest) void handleStop(); }, 120_000);
    wakeSession.current = session;
    void handleStartHost(undefined, true);
  };
  useEffect(() => {
    if (!hasTauriRuntime()) return;
    const unlisten = listen("vmax://wake-request", () => onWakeRequest.current());
    return () => { void unlisten.then((stop) => stop()).catch(() => {}); };
  }, []);
  // The guest left: stop hosting after a grace period that covers a quick reconnect.
  useEffect(() => {
    const session = wakeSession.current;
    if (!session) return;
    if (telemetry.role !== "host") {
      if (session.hosting) { // Stopped by hand or by a timer.
        window.clearTimeout(session.timer);
        wakeSession.current = null;
      }
      return;
    }
    session.hosting = true;
    if (telemetry.phase === "connected") {
      session.sawGuest = true;
      window.clearTimeout(session.timer);
      return;
    }
    if (!session.sawGuest) return;
    window.clearTimeout(session.timer);
    session.timer = window.setTimeout(() => { if (wakeSession.current === session) void handleStop(); }, 60_000);
  }, [telemetry.phase, telemetry.role]);

  async function connectToDevice(device: AccountDevice) {
    if (!device.invite) return;
    let invite = device.invite;
    if (invite.startsWith("vmax://wake")) {
      setUiError(null);
      setWakingDevice(device.id);
      try {
        invite = await invoke<string>("wake_device", { link: invite });
      } catch (error) {
        setUiError(`Could not wake ${device.name}: ${String(error)}`);
        return;
      } finally {
        setWakingDevice(null);
      }
    }
    void handleJoin(undefined, false, { code: invite });
  }

  async function refreshAccountDevices() {
    if (!signedIn) return;
    try {
      const devices = await invoke<AccountDevice[]>("account_devices");
      setAccountDevices(devices);
      setAccountDevicesError(null);
    } catch (error) {
      setAccountDevicesError(String(error));
    }
  }
  useEffect(() => {
    if (!signedIn || page !== "home" || view !== "lobby") return;
    void refreshAccountDevices();
    const timer = window.setInterval(() => void refreshAccountDevices(), 30_000);
    return () => window.clearInterval(timer);
  }, [signedIn, page, view]);

  // Account settings: on sign-in take the account's copy if it is newer, then upload every change.
  const settingsSynced = useRef<string | null>(null);
  const [settingsReady, setSettingsReady] = useState(false);
  const configRef = useRef(config);
  configRef.current = config;
  useEffect(() => {
    setSettingsReady(false);
    settingsSynced.current = null;
    if (!signedIn) return;
    let cancelled = false;
    void invoke<{ settings: string; updated: number } | null>("account_load_settings").then((cloud) => {
      if (cancelled) return;
      const localUpdated = Number(localStorage.getItem("vmax.settingsUpdated") ?? 0);
      if (cloud && cloud.updated > localUpdated) {
        const local = configRef.current.network;
        const next = parseConfig(cloud.settings);
        const merged = { ...next, network: { ...next.network, turnServer: local.turnServer, turnUsername: local.turnUsername, turnPassword: local.turnPassword } };
        settingsSynced.current = cloudSettingsJson(merged);
        localStorage.setItem("vmax.settingsUpdated", String(cloud.updated));
        replaceConfig(merged);
      } else {
        settingsSynced.current = "";
      }
      setSettingsReady(true);
    }).catch(() => { /* Offline: keep local settings and retry on the next sign-in. */ });
    return () => { cancelled = true; };
  }, [signedIn, replaceConfig]);
  useEffect(() => {
    if (!signedIn || !settingsReady || settingsSynced.current === null) return;
    const json = cloudSettingsJson(config);
    if (json === settingsSynced.current) return;
    const timer = window.setTimeout(() => {
      const updated = Math.floor(Date.now() / 1000);
      void invoke("account_save_settings", { settings: json, updated }).then(() => {
        settingsSynced.current = json;
        try { localStorage.setItem("vmax.settingsUpdated", String(updated)); } catch { /* Next change retries. */ }
      }).catch(() => {});
    }, 3000);
    return () => window.clearTimeout(timer);
  }, [signedIn, settingsReady, config]);

  function setAlwaysOn(on: boolean) {
    setAlwaysAvailable(on);
    storeFlag("vmax.alwaysAvailable", on);
  }

  async function updateSavedConnections(update: SavedConnectionUpdate) {
    const next = await invoke<SavedConnections>("update_saved_connections", { update });
    setSaved(next);
    if (update.kind === "remember_peer" && telemetry.role === "client") {
      setPage("friends");
      setMode("join");
    }
    if (update.kind === "accept_friend_request" || (update.kind === "set_auto_host" && update.endpoint)
      || (update.kind === "set_device_automatic" && update.role === "host" && update.enabled)) {
      setAutomaticAttempts(0);
      setAutoSuspended(false);
    }
  }

  function openSettings(tab: SettingsTab = "video") {
    setSettingsTab(tab);
    setSettingsOpen(true);
  }

  function openSessions() {
    setPage("sessions");
    setMode(defaultMode);
    setJoinTab("invite");
  }

  useEffect(() => {
    if (!hasTauriRuntime() || settingsOpen || qrOpen || busy || !!friendAction || isSessionActive || view !== "lobby") return;
    const approvedRequest = saved.devices.find((device) => device.role === "host"
      && requestedFriends.includes(device.fingerprint) && friendAccess[device.fingerprint]);
    if (autoSuspended && !approvedRequest) return;
    const host = approvedRequest ?? saved.devices.find((device) => device.role === "host" && device.automatic);
    const endpoint = canHost && !approvedRequest ? saved.autoHostEndpoint : null;
    if (!host && !endpoint) return;
    let started = false;
    const connect = () => {
      // Do not gate networking on WebView visibility. A minimized/unfocused
      // VmaX window must still establish its approved automatic session and
      // keep the native transport alive; Windows background scheduling is
      // handled by the Rust process policy, not by pausing the UI loop.
      if (started || stopping.current) return;
      started = true;
      setAutomaticAttempts((attempts) => attempts + 1);
      if (endpoint) void handleStartHost(endpoint, true);
      else if (host) void handleJoin(host, true);
    };
    const delay = Math.min(30_000, 1_000 * 2 ** Math.min(automaticAttempts, 5));
    const timer = window.setTimeout(connect, delay);
    document.addEventListener("visibilitychange", connect);
    window.addEventListener("online", connect);
    return () => {
      window.clearTimeout(timer);
      document.removeEventListener("visibilitychange", connect);
      window.removeEventListener("online", connect);
    };
  }, [saved, autoSuspended, automaticAttempts, settingsOpen, qrOpen, busy, friendAction, friendAccess, requestedFriends, isSessionActive, view, config, enableStun, relayOnly, directOnly, canHost]);

  useEffect(() => {
    if (dropRetries === null || dropRetries >= 5 || !lastJoin || settingsOpen || qrOpen || busy || isSessionActive || view !== "lobby") return;
    // Saved hosts marked automatic are already retried by the effect above.
    if ("fingerprint" in lastJoin && saved.devices.some((device) => device.role === "host"
      && device.fingerprint === lastJoin.fingerprint && device.automatic)) return;
    let started = false;
    const rejoin = () => {
      if (started || stopping.current) return;
      started = true;
      setDropRetries(dropRetries + 1);
      rejoinInFlight.current = true;
      try {
        rejoinLastStream();
      } finally {
        rejoinInFlight.current = false;
      }
    };
    const timer = window.setTimeout(rejoin, 1_000 * 2 ** dropRetries);
    window.addEventListener("online", rejoin);
    return () => {
      window.clearTimeout(timer);
      window.removeEventListener("online", rejoin);
    };
  }, [dropRetries, lastJoin, saved, settingsOpen, qrOpen, busy, isSessionActive, view]);

  // Scan automatically the first time the Discover tab is opened, and refresh
  // whenever the session returns to idle so the list reflects live hosts.
  useEffect(() => {
    if (joinTab === "discover" && mode === "join" && !isSessionActive && !busy) {
      void runDiscoveryScan();
    }
    // Intentionally narrow: only re-scan when the tab opens or the session resets.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [joinTab, mode, isSessionActive]);

  async function pasteInvite() {
    try {
      const text = await navigator.clipboard.readText();
      if (text.trim()) {
        setInviteInput(text.trim());
        setUiError(null);
      }
    } catch {
      document.getElementById("vmax-invite")?.focus();
      setUiError(isAndroid ? "Touch and hold the invite field to paste." : "Use Ctrl+V in the invite field.");
    }
  }

  const titleBar = (
    <TitleBar
      settingsOpen={settingsOpen}
      onOpenSettings={() => openSettings()}
      account={account?.configured ? {
        email: account.email,
        signedIn,
        name: friendsState.profile?.name ?? null,
        avatar: friendsState.profile?.avatar ?? localAvatar,
        badge: friendsState.profile?.badge ?? null,
      } : null}
      onOpenAccount={() => openSettings("account")}
      updateVersion={isSessionActive ? null : update?.version ?? null}
      onOpenUpdate={() => openSettings("general")}
      status={sessionStatus}
      live={isSessionActive}
      onOpenAppearance={() => {
        if (view === "streaming") openSettings("customization");
        else setPage("appearance");
      }}
    />
  );

  return (
    <>
      {showFirstRun && (
        <FirstRun canHost={canHost} google={!!account?.google} onDone={(nowSignedIn, keepAvailable) => {
          storeFlag("vmax.firstRunDone", true);
          setShowFirstRun(false);
          if (keepAvailable) setAlwaysOn(true);
          if (nowSignedIn) void refreshAccount();
        }} />
      )}
      <div role="log" aria-label="Player activity" className="pointer-events-none fixed inset-x-4 top-14 z-[80] flex flex-col items-end gap-2">
        {playerNotices.map(({ id, text }) => (
          <div key={id} className="rounded-lg border border-zinc-700 bg-zinc-950 px-3 py-2 text-sm text-zinc-100 shadow-lg">
            {text}
          </div>
        ))}
      </div>
      {update && !updateDismissed && !isStreaming && !busy && !settingsOpen && (
        <aside role="status" className="fixed z-[60] bottom-4 left-4 max-w-[calc(100vw-2rem)] space-y-3 rounded-xl border border-zinc-700 bg-zinc-950 p-4 text-sm text-zinc-100 shadow-xl">
          <h2 className="font-semibold">VmaX {update.version} is {update.ready ? "ready" : "available"}</h2>
          {update.ready ? <p>It starts the next time you open VmaX.</p> : update.installable && <p>{INSTALL_NOTE}</p>}
          <div className="vmax-chip-row">
            <UpdateButton update={update} installing={updateInstalling} sessionActive={isSessionActive}
              onInstall={() => void installUpdate()} onRestart={restartToUpdate} />
            <button type="button" className="vmax-secondary" onClick={() => setUpdateDismissed(true)}>Later</button>
          </div>
        </aside>
      )}
      {viewerRequest && (
        <aside role="alertdialog" aria-label="Viewer wants to connect" className="fixed z-[90] bottom-4 right-4 max-w-[calc(100vw-2rem)] space-y-3 rounded-xl border border-zinc-700 bg-zinc-950 p-4 text-sm text-zinc-100 shadow-xl">
          <h2 className="font-semibold">Someone wants to connect</h2>
          <p>If you allow them, they see this screen and can use the keyboard, mouse and controller.</p>
          <div className="vmax-chip-row">
            <button type="button" className="vmax-primary" onClick={() => { setViewerRequest(false); void invoke("answer_join_request", { allow: true }).catch((error) => setUiError(String(error))); }}>Allow</button>
            <button type="button" className="vmax-secondary" onClick={() => { setViewerRequest(false); void invoke<boolean>("answer_join_request", { allow: false }).then((perViewer) => { if (!perViewer) void handleStop(); }, () => void handleStop()); }}>Deny</button>
          </div>
        </aside>
      )}
      {canHost && friendRequests.length > 0 && (
        <aside aria-label="Friend requests" className="fixed z-[70] bottom-4 right-4 max-w-[calc(100vw-2rem)] space-y-2 rounded-xl border border-zinc-700 bg-zinc-950 p-4 text-sm text-zinc-100 shadow-xl">
          <h2 className="font-semibold">Join requests</h2>
          {friendRequests.map((fingerprint) => {
            const friend = saved.devices.find((device) => device.role === "client" && device.fingerprint === fingerprint);
            return friend && <div className="vmax-chip-row" key={fingerprint}>
              <span>{friend.name} wants to join</span>
              <button type="button" className="vmax-primary" disabled={!!friendAction || busy || view === "streaming"} onClick={() => void resolveFriendRequest(fingerprint, true)}>Accept</button>
              <button type="button" className="vmax-secondary" disabled={!!friendAction} onClick={() => void resolveFriendRequest(fingerprint, false)}>Decline</button>
            </div>;
          })}
          {friendInboxError && <p role="alert">{friendInboxError}</p>}
        </aside>
      )}
      {canHost && friendsState.knocks.length > 0 && (
        <aside aria-label="Friends asking to connect" className="vmax-knocks vmax-glass-card fixed z-[75] bottom-4 right-4 max-w-[calc(100vw-2rem)] space-y-3 p-4 text-sm">
          {friendsState.knocks.map((request) => (
            <div key={request.friendUid} className="space-y-2">
              <p><strong>{request.name}</strong> wants to connect to this PC.</p>
              <p className="vmax-muted">{hostInvite
                ? "Allow lets them in once, with the controls you set for them."
                : "Allow starts hosting and lets them in once, with the controls you set for them."}</p>
              <div className="vmax-chip-row">
                <button type="button" className="vmax-primary" disabled={busy || view === "streaming"} onClick={() => void allowKnock(request)}>Allow</button>
                <button type="button" className="vmax-secondary" onClick={() => {
                  friendsState.setKnocks((previous) => previous.filter((item) => item.friendUid !== request.friendUid));
                  if (friendsState.profile) void declineKnock(friendsState.profile, request.friendUid).catch(() => {});
                }}>Decline</button>
              </div>
            </div>
          ))}
        </aside>
      )}
      {view === "streaming" ? (
        <div className="vmax-stream-page flex h-[100dvh] min-h-0 flex-col overflow-hidden bg-black">
          {canChangeStreamWindow && !streamFullscreen && (
            <div data-stream-controls>
              {titleBar}
            </div>
          )}
          <StreamViewer
            connected={isConnected}
            relayed={telemetry.relayed}
            connectionPath={telemetry.connection_path}
            relayReason={telemetry.relay_reason}
            resolution={config.video.resolution}
            pingMs={livePingMs}
            activePeerAddr={telemetry?.active_peer_addr}
            packetLossPct={telemetry.peer_packet_loss_pct ?? undefined}
            videoPacketsReceived={telemetry.video_packets_rx ?? 0}
            videoFramesReceived={telemetry.video_frames_rx}
            droppedFrames={telemetry.video_frames_dropped}
            fecRecoveredShards={telemetry.fec_recovered_shards}
            udpReceiveRingDrops={telemetry.udp_receive_ring_drops ?? 0}
            udpMissingDataPackets={telemetry.udp_missing_data_packets ?? 0}
            networkBitrateMbps={telemetry.media_bitrate_mbps}
            hostTargetBps={telemetry.target_bitrate_bps}
            hardwareCursor={config.network.hardwareCursor}
            nativeFps={hardware.fps}
            viewerSharpness={config.video.viewerSharpness}
            showTelemetryPill={config.customization.statsOverlay}
            controllerOpacity={config.customization.controllerOpacity}
            controllerSize={config.customization.controllerSize}
            settingsOpen={settingsOpen}
            fullscreen={canChangeStreamWindow ? streamFullscreen : undefined}
            onToggleFullscreen={() => setWindowPreference({ fullscreen: !streamFullscreen })}
            windowModeError={windowModeError}
            onOpenSettings={() => openSettings()}
            onOpenFriends={isConnected ? () => openSettings("connections") : undefined}
            onDisconnect={() => void handleStop()}
          />
        </div>
      ) : (
        <div className="vmax-shell">
          {titleBar}
          <div className="vmax-workspace">
          <nav className="vmax-nav" aria-label="Main navigation">
            <button type="button" aria-pressed={page === "home"} onClick={() => { setPage("home"); setMode("join"); }}><Link2 size={20} />Connect</button>
            {canHost && <button type="button" aria-pressed={page === "sessions"} onClick={openSessions}><Radio size={20} />Host{view === "hosting" && <span className="vmax-live-dot" data-live="true" aria-label="live" />}</button>}
            <button type="button" aria-pressed={page === "friends"} onClick={() => { setPage("friends"); setMode("join"); }}><Users size={20} />Friends
              {friendsState.friends.some((friend) => friend.status === "incoming") && <span className="vmax-nav-badge" aria-label="new requests">{friendsState.friends.filter((friend) => friend.status === "incoming").length}</span>}</button>
            <button type="button" aria-pressed={page === "preview"} onClick={() => setPage("preview")}><MonitorPlay size={20} /><span>Stream <span className="vmax-nav-long">Preview</span></span></button>
            <button type="button" aria-pressed={page === "appearance"} onClick={() => setPage("appearance")}><Palette size={20} />Appearance</button>
            {signedIn && friendsState.isAdmin && (
              <button type="button" aria-pressed={page === "admin"} onClick={() => setPage("admin")}><Shield size={20} />Admin</button>
            )}
          </nav>
          {view === "hosting" && page === "sessions" ? (
              <HostingDashboard
                telemetry={telemetry}
                hardware={hardware}
                pingSamples={sparklineSamples}
                config={config}
                logs={logs}
                busy={busy}
                hostOnlyInput={hostOnlyInput}
                guestPermissions={guestPermissions}
                onGuestPermissions={async (permissions) => {
                  await invoke("set_guest_input_permissions", { ...permissions });
                  setGuestPermissions(permissions);
                }}
                onToggleHostOnly={async () => {
                  await invoke("set_host_only_input", { enabled: !hostOnlyInput });
                  setHostOnlyInput(!hostOnlyInput);
                }}
                switchingToApprovedHosting={!!saved.autoHostEndpoint && !telemetry.saved_session && !autoSuspended}
                onOpenFriends={isConnected && telemetry.peer_savable ? () => openSettings("connections") : undefined}
                slotPermissions={friendsState.slotPermissions}
                onSlotPermissions={async (slot, permissions) => {
                  await invoke("set_guest_slot_permissions", { slot, ...permissions });
                  friendsState.setSlotPermissions((previous) => ({ ...previous, [slot]: permissions }));
                }}
                onRemoveGuest={async (slot) => { await invoke("remove_guest", { slot }); }}
                friendSlots={friendsState.friendSlots}
                friends={friendsState.friends}
                resolutionLabel={config.video.resolution === "native" ? "Native" : config.video.resolution}
                onStopHosting={() => { void handleStop(!!saved.autoHostEndpoint && !telemetry.saved_session && !autoSuspended); }}
              />
          ) : (
          <main className="vmax-lobby vmax-workspace-content">
            <section className="vmax-panel">
              {friendsState.announcement && dismissedAnnAt !== friendsState.announcement.updated && (
                <div className="vmax-announcement" data-kind={friendsState.announcement.kind} role="status">
                  <span className="flex items-start gap-2.5 min-w-0">
                    <Megaphone size={16} className="mt-0.5 shrink-0" aria-hidden="true" />
                    <span className="min-w-0">
                      {friendsState.announcement.title && <strong className="block">{friendsState.announcement.title}</strong>}
                      {friendsState.announcement.body && <span className="block text-xs opacity-90">{friendsState.announcement.body}</span>}
                    </span>
                  </span>
                  <button
                    type="button"
                    className="vmax-icon-button"
                    aria-label="Dismiss announcement"
                    onClick={() => {
                      const stamp = friendsState.announcement?.updated ?? Date.now();
                      setDismissedAnnAt(stamp);
                      try { localStorage.setItem("vmax.dismissedAnnouncement", String(stamp)); } catch { /* ignore */ }
                    }}
                  >
                    <X size={14} />
                  </button>
                </div>
              )}
              {page === "home" && (
                <header className="vmax-home">
                  <div><p className="vmax-kicker">Connect</p><h1>Connect to a computer</h1><p>Paste an invite, scan a QR code or pick a device.</p></div>
                </header>
              )}
              {page === "home" && signedIn && (
                <section className="vmax-form" aria-label="My devices">
                  <div className="vmax-row">
                    <span><strong>My devices{otherDevices.length > 0 && <span className="vmax-chip vmax-chip-accent">{otherDevices.filter(deviceReady).length} ready</span>}</strong><small>Same account, no code needed</small></span>
                    <button type="button" className="vmax-secondary" aria-label="Refresh my devices" onClick={() => void refreshAccountDevices()}><RefreshCw size={16} /></button>
                  </div>
                  {otherDevices.length === 0 && !accountDevicesError && (
                    <p className="vmax-status">Sign in on your other PC to see it here.</p>
                  )}
                  {otherDevices.length > 0 && <div className="vmax-list">{otherDevices.map((device) => (
                    <div className="vmax-computer" key={device.id}>
                      <Monitor size={20} /><div><strong>{device.name}</strong><small>{deviceReady(device) ? "Ready to connect" : "Not hosting right now"}</small></div>
                      <div className="vmax-chip-row">
                        <button type="button" className="vmax-primary" disabled={!deviceReady(device) || busy || isSessionActive || !!wakingDevice}
                          onClick={() => void connectToDevice(device)}>{wakingDevice === device.id ? "Waking…" : "Connect"}</button>
                      </div>
                    </div>
                  ))}</div>}
                  {accountDevicesError && <p className="vmax-status">{accountDevicesError}</p>}
                </section>
              )}
              {page === "friends" && (
                <>
                  <header className="vmax-home">
                    <div><p className="vmax-kicker">Friends</p><h1>Friends</h1><p>See who’s online, connect to their computers in one click, and choose what each friend can control on yours.</p></div>
                    {savedHosts.length > 0 && <button type="button" className="vmax-secondary" onClick={() => openSettings("connections")}>Manage saved</button>}
                  </header>
                  <FriendsPage
                    signedIn={signedIn}
                    accountsAvailable={!!account?.configured}
                    profile={friendsState.profile}
                    onProfile={friendsState.setProfile}
                    onAvatar={handleAvatarChange}
                    friends={friendsState.friends}
                    onFriends={friendsState.setFriends}
                    error={friendsState.error}
                    loading={friendsState.loading}
                    onRefresh={friendsState.refresh}
                    canConnect={!busy && !isSessionActive && view === "lobby"}
                    onSignIn={() => openSettings("account")}
                    onConnect={(invite) => connectToFriend(invite)}
                    savedComputers={<>
                      <h2 className="vmax-section-title">Saved computers and invites</h2>
              {canHost && (
                <section className="vmax-form" aria-label="This computer">
                  <div className="vmax-computer vmax-this-computer">
                    <Monitor size={20} />
                    <div><strong>This computer</strong><small>Share a link or QR code</small></div>
                    <div className="vmax-chip-row">
                      <button type="button" className="vmax-primary" disabled={busy || isSessionActive} onClick={() => void handleStartHost()}><Share2 size={16} /> Share</button>
                      {saved.autoHostEndpoint && (
                        <button type="button" className="vmax-secondary" disabled={busy || isSessionActive}
                          title="Only friends you accepted before can join"
                          onClick={() => {
                            setAutoSuspended(false);
                            setAutomaticAttempts(0);
                            if (saved.autoHostEndpoint) void handleStartHost(saved.autoHostEndpoint, true);
                          }}><Radio size={16} /> Friends only</button>
                      )}
                    </div>
                  </div>
                </section>
              )}
              {savedHosts.length === 0 && (
                <section className="vmax-empty" aria-label="Friends">
                  <h2>No saved computers yet</h2>
                  <p>Join a friend once with their invite link or code below and their computer shows up here.</p>
                </section>
              )}
              {savedHosts.length > 0 && (
                <section className="vmax-form" aria-label="Friends">
                  <div className="vmax-field-row vmax-friend-tools">
                    {savedHosts.length > 3 && (
                      <label className="vmax-search">
                        <Search size={15} aria-hidden="true" />
                        <input type="search" aria-label="Search friends’ computers" placeholder="Search" value={friendSearch}
                          onChange={(event) => setFriendSearch(event.target.value)} autoCapitalize="none" autoCorrect="off" spellCheck={false} />
                      </label>
                    )}
                    <div className="vmax-switch" aria-label="Filter friends">
                      <button type="button" aria-pressed={!favoritesOnly} onClick={() => setFavoritesOnly(false)}>All</button>
                      <button type="button" aria-pressed={favoritesOnly} onClick={() => setFavoritesOnly(true)}>Favorites</button>
                    </div>
                  </div>
                  {visibleHosts.length === 0 && <p className="vmax-status">{friendQuery ? "No computer matches that name." : "Star a computer to pin it here."}</p>}
                  {visibleHosts.length > 0 && <div className="vmax-list">{visibleHosts.map((device) => (
                    <div className="vmax-computer" key={device.fingerprint}>
                      <Monitor size={20} /><div><strong>{device.name}</strong><small>{device.endpoint.startsWith("wss:") ? "Internet" : "Local network"}{requestedFriends.includes(device.fingerprint) ? " · request sent" : ""}</small></div>
                      <button type="button" className="vmax-secondary" aria-label={favorites.includes(device.fingerprint) ? "Remove favorite" : "Add favorite"} aria-pressed={favorites.includes(device.fingerprint)} onClick={() => {
                        const next = favorites.includes(device.fingerprint) ? favorites.filter((id) => id !== device.fingerprint) : [...favorites, device.fingerprint];
                        setFavorites(next);
                        try { localStorage.setItem("vmax.favorites", JSON.stringify(next)); } catch { /* Keep the current selection. */ }
                      }}><Star size={15} fill={favorites.includes(device.fingerprint) ? "currentColor" : "none"} /></button>
                      <div className="vmax-chip-row">
                        {requestedFriends.includes(device.fingerprint) && (
                          <button type="button" className="vmax-secondary" onClick={() => setRequestedFriends((previous) => previous.filter((id) => id !== device.fingerprint))}>Stop waiting</button>
                        )}
                        {friendAccess[device.fingerprint] !== false && (
                          <button type="button" className="vmax-primary" disabled={busy || isSessionActive || !!friendAction} onClick={() => void handleJoin(device)}>{lastFriend === device.fingerprint ? "Reconnect" : "Connect"}</button>
                        )}
                        {friendAccess[device.fingerprint] !== true && (
                          <button type="button" className="vmax-secondary" disabled={busy || isSessionActive || !!friendAction} onClick={() => void requestFriendAccess(device)}>
                            {requestedFriends.includes(device.fingerprint) ? "Request sent · Resend" : "Request to join"}
                          </button>
                        )}
                      </div>
                    </div>
                  ))}</div>}
                  {friendInboxError && !friendRequests.length && <p className="vmax-status">{friendInboxError}</p>}
                </section>
              )}
              {(
                <form className="vmax-form" aria-label="Join a friend" onSubmit={(event) => { event.preventDefault(); if (!busy && !isSessionActive) void handleJoin(); }}>
                  <label htmlFor="vmax-friend-invite">Join with an invite link or code</label>
                  <div className="vmax-field-row vmax-friend-invite-row">
                    <input id="vmax-friend-invite" value={inviteInput} onChange={(event) => setInviteInput(event.target.value)} placeholder="XXXX-XXXX or vmax://join/…" inputMode="url" enterKeyHint="go" autoCapitalize="none" autoCorrect="off" spellCheck={false} disabled={busy || isSessionActive} />
                    <button type="button" className="vmax-secondary" disabled={busy || isSessionActive} onClick={pasteInvite}>Paste</button>
                    <button type="button" className="vmax-secondary" aria-label="Scan QR" title="Scan QR" disabled={busy || isSessionActive} onClick={() => setQrOpen(true)}><ScanLine size={17} /></button>
                    <button type="submit" className="vmax-primary" disabled={busy || isSessionActive || !inviteInput.trim()}><ArrowRight size={17} /> Join</button>
                  </div>
                </form>
              )}
                    </>}
                  />
                </>
              )}
              {(page === "home" || page === "sessions") && (page === "sessions" && mode === "host" ? (
                <>
                  <header className="vmax-home">
                    <div><p className="vmax-kicker">Host</p><h1>Host this PC</h1><p>Share this screen at {config.video.resolution === "native" ? "native resolution" : config.video.resolution} and {config.video.framerate} FPS.</p></div>
                  </header>
                  <div className="vmax-group vmax-form">
                    <div className="vmax-row">
                      <span><strong><label htmlFor="vmax-capture-display">Monitor to share</label></strong><small>Auto picks the main display</small></span>
                    <div className="vmax-field-row">
                      <select id="vmax-capture-display" value={captureDisplay} disabled={busy || isSessionActive}
                        onChange={(event) => setCaptureDisplay(event.target.value)}>
                        <option value="">Automatic</option>
                        {captureDisplay && !displays.some((display) => display.id === captureDisplay) &&
                          <option value={captureDisplay}>Selected monitor unavailable</option>}
                        {displays.map((display, index) => <option key={display.id} value={display.id}>
                          {display.id.match(/\d+$/)?.[0] ? `Display ${display.id.match(/\d+$/)?.[0]}` : `Monitor ${index + 1}`} · {display.width} × {display.height} ({display.x}, {display.y})
                        </option>)}
                      </select>
                      <button type="button" className="vmax-secondary" aria-label="Refresh monitors" disabled={busy || isSessionActive}
                        onClick={() => void refreshDisplays()}><RefreshCw size={16} /></button>
                    </div>
                    </div>
                    <label className="vmax-row">
                      <span><strong>Match the viewer’s screen</strong><small>Resize to one viewer’s screen</small></span>
                      <input type="checkbox" checked={matchViewerDisplay} disabled={!captureDisplay || busy || isSessionActive}
                        onChange={(event) => setMatchViewerDisplay(event.target.checked)} />
                    </label>
                    <label className="vmax-row">
                      <span><strong>Host-only input</strong><small>Viewers only watch</small></span>
                      <input type="checkbox" checked={hostOnlyInput} disabled={busy || isSessionActive}
                        onChange={(event) => setHostOnlyInput(event.target.checked)} />
                    </label>
                    <label className="vmax-row">
                      <span><strong>Always available</strong><small>{signedIn
                        ? "Your devices and friends can start a session"
                        : "Sign in to use this"}</small></span>
                      <input type="checkbox" checked={alwaysAvailable} onChange={(event) => setAlwaysOn(event.target.checked)} />
                    </label>
                  </div>
                  {displayError && <p className="vmax-error" role="alert">{displayError}</p>}
                  <button type="button" aria-label="Start hosting" className="vmax-tile vmax-tile-primary" disabled={busy || isSessionActive} onClick={() => void handleStartHost()}>
                    <Globe size={20} /><span>Start hosting<small>Home network or internet</small></span><ArrowRight size={16} />
                  </button>
                </>
              ) : (
                <>
                  <div className="vmax-switch" aria-label="Join method">
                    <button type="button" aria-pressed={joinTab === "invite"} onClick={() => setJoinTab("invite")}><Link2 size={16} /> Invite link</button>
                    <button type="button" aria-pressed={joinTab === "discover"} onClick={() => setJoinTab("discover")}><Wifi size={16} /> Nearby LAN</button>
                  </div>

                  {joinTab === "invite" ? (
                    <form className="vmax-form" onSubmit={(event) => { event.preventDefault(); if (!busy && !isSessionActive) void handleJoin(); }}>
                      <label htmlFor="vmax-invite">Invite link or code</label>
                      <div className="vmax-field-row vmax-invite-row">
                        <input id="vmax-invite" value={inviteInput} onChange={(event) => setInviteInput(event.target.value)} placeholder="XXXX-XXXX or vmax://join/…" inputMode="url" enterKeyHint="go" autoCapitalize="none" autoCorrect="off" spellCheck={false} disabled={busy || isSessionActive} />
                        <button type="button" className="vmax-secondary" disabled={busy || isSessionActive} onClick={pasteInvite}>Paste</button>
                        <button type="button" className="vmax-secondary" aria-label="Scan QR" title="Scan QR" disabled={busy || isSessionActive} onClick={() => setQrOpen(true)}><ScanLine size={17} /></button>
                      </div>
                      {canChangeStreamWindow && (
                        <label className="vmax-inline">Viewer mode
                          <select aria-label="Viewer mode" value={windowPreference.fullscreen ? "fullscreen" : "windowed"} onChange={(event) => setWindowPreference({ fullscreen: event.target.value === "fullscreen" })}>
                            <option value="windowed">Windowed</option>
                            <option value="fullscreen">Fullscreen</option>
                          </select>
                        </label>
                      )}
                      <button type="submit" className="vmax-primary vmax-join-button" disabled={busy || isSessionActive || !inviteInput.trim()}><ArrowRight size={17} /> Join stream</button>
                    </form>
                  ) : (
                    <div className="vmax-form">
                      <div className="vmax-inline"><span>{scanning ? "Looking for hosts…" : discoveredHosts.length + relayRooms.length ? "Available hosts" : "No hosts found"}</span>
                        <button type="button" className="vmax-secondary" onClick={() => void runDiscoveryScan()} disabled={busy || scanning || isSessionActive}><RefreshCw size={15} /> Refresh</button>
                      </div>
                      {scanError && <p className="vmax-error" role="alert">{scanError}</p>}
                      {discoveredHosts.length + relayRooms.length > 0 && <div className="vmax-list">
                      {discoveredHosts.map((host) => (
                        <button key={host.endpoint + host.code} type="button" className="vmax-device" disabled={busy || isSessionActive} onClick={() => void handleJoin(undefined, false, { code: host.code, endpoint: host.endpoint })}>
                          <Wifi size={17} /><span>{host.name ?? "VmaX host"}<small>{host.code}</small></span><ArrowRight size={15} />
                        </button>
                      ))}
                      {relayRooms.map((room) => (
                        <button key={room.code} type="button" className="vmax-device" disabled={busy || isSessionActive} onClick={() => void handleJoin(undefined, false, { code: room.code })}>
                          <Globe size={17} /><span>{room.name ?? "VmaX host"}<small>{room.code}</small></span><ArrowRight size={15} />
                        </button>
                      ))}
                      </div>}
                    </div>
                  )}
                </>
              ))}

              {page === "preview" && (
                <StreamPreview
                  customization={config.customization}
                  onUpdate={updateCustomization}
                  resolutionLabel={config.video.resolution === "native" ? "Native" : config.video.resolution}
                  framerate={config.video.framerate}
                  bitrateMbps={config.video.bitrateMbps}
                  streamPalette={streamPalette}
                  onUseAccent={(color) => setAppearance({ ...appearance, accentMode: "custom", accent: color })}
                />
              )}
              {page === "appearance" && (
                <AppearanceStudio
                  appearance={appearance}
                  onChange={setAppearance}
                  wallpaper={wallpaper}
                  onWallpaper={setWallpaper}
                  streamPalette={streamPalette}
                />
              )}
              {page === "admin" && signedIn && friendsState.isAdmin && friendsState.profile && (
                <AdminConsole
                  myUid={friendsState.profile.uid}
                  announcement={friendsState.announcement}
                  onAnnouncement={(next) => {
                    friendsState.setAnnouncement(next);
                    setDismissedAnnAt(null);
                  }}
                  onSelfBadge={(badge) => {
                    friendsState.setProfile((prev) => prev ? { ...prev, badge } : prev);
                  }}
                  onRefreshFriends={() => friendsState.refresh(true)}
                />
              )}
              {busy && <p role="status" className="vmax-status">Connecting…</p>}
              {(uiError || telemetry.last_error) && (
                <div className="vmax-error-row">
                  <p role="alert" className="vmax-error">{uiError ?? telemetry.last_error}</p>
                  <button type="button" className="vmax-secondary" onClick={() => void copyErrorReport(uiError ?? telemetry.last_error ?? "")}>
                    {reportCopied ? "Copied" : "Copy error report"}
                  </button>
                </div>
              )}
              {isSessionActive && <button type="button" className="vmax-secondary" disabled={busy} onClick={() => void handleStop()}><Square size={14} /> Disconnect</button>}
              {lastJoin && !isSessionActive && (!('fingerprint' in lastJoin) || savedHosts.some((host) => host.fingerprint === lastJoin.fingerprint)) && (
                <button type="button" className="vmax-secondary" disabled={busy} onClick={rejoinLastStream}>Rejoin last stream</button>
              )}

              {(page === "home" || page === "sessions") && <details className="vmax-disclosure">
                <summary><SlidersHorizontal size={16} /> {page === "sessions" && mode === "host" ? "Host options" : "Network & Relay Options"}<ChevronDown size={15} /></summary>
                <div className="vmax-form vmax-options">
                  <p className="vmax-section-label">Connection</p>
                  <div className="vmax-group">
                    <div className="vmax-row vmax-row-stack">
                      <span><strong><label htmlFor="vmax-endpoint">Relay address</label></strong><small>Finds peers online</small></span>
                      <div className="vmax-field-row">
                        <input id="vmax-endpoint" value={signalingUrl} onChange={(event) => { chooseSignalingUrl(event.target.value); setRelayTestResult(null); }} disabled={busy || isSessionActive || relayTesting} placeholder="ws://127.0.0.1:8787" />
                        <button type="button" className="vmax-secondary" disabled={busy || isSessionActive || relayTesting || !signalingUrl.trim()}
                          onClick={() => void testRelay()}>{relayTesting ? "Testing…" : "Test relay"}</button>
                      </div>
                      {relayTestResult && <p className="vmax-status" role="status">{relayTestResult}</p>}
                    </div>
                    {page === "sessions" && mode === "host" && (
                      <>
                        <label className="vmax-row">
                          <span><strong>Try direct internet</strong><small>Lowest delay</small></span>
                          <input type="checkbox" checked={enableStun} disabled={isSessionActive || useRelayOnly} onChange={(event) => setEnableStun(event.target.checked)} />
                        </label>
                        <label className="vmax-row">
                          <span><strong>Always use the relay</strong><small>Slower, but works on strict networks</small></span>
                          <input type="checkbox" checked={relayOnly} disabled={busy || isSessionActive}
                            onChange={(event) => { setRelayOnly(event.target.checked); if (event.target.checked) setDirectOnly(false); }} />
                        </label>
                        <label className="vmax-row">
                          <span><strong>Guest controller only</strong><small>No keyboard or mouse</small></span>
                          <input type="checkbox" checked={guestControllerOnly} disabled={busy || isSessionActive}
                            onChange={(event) => setGuestControllerOnly(event.target.checked)} />
                        </label>
                      </>
                    )}
                    {page === "sessions" && (
                      <label className="vmax-row">
                        <span><strong>Direct only, never relay</strong><small>Stops instead of using a relay</small></span>
                        <input type="checkbox" checked={directOnly} disabled={busy || isSessionActive}
                          onChange={(event) => { setDirectOnly(event.target.checked); if (event.target.checked) setRelayOnly(false); }} />
                      </label>
                    )}
                  </div>
                  <div className="vmax-chip-row">
                    <button type="button" className="vmax-secondary" disabled={busy || isSessionActive} onClick={() => { chooseSignalingUrl(DEFAULT_SIGNALING_URL); setRelayOnly(false); }}>Use local Wi-Fi or hotspot</button>
                    {page === "sessions" && mode === "host" && <button type="button" className="vmax-secondary" onClick={() => openSettings("connections")}>Manage relay addresses</button>}
                  </div>
                  {page === "sessions" && mode === "host" && (
                    <>
                      <p className="vmax-section-label">Quality</p>
                      <fieldset disabled={busy || isSessionActive} className="vmax-group">
                        <div className="vmax-row vmax-row-stack">
                          <span><strong>Preset</strong><small>{recommended ? "Dot marks the best fit for this PC" : "Resolution, FPS and bitrate"}</small></span>
                          <div className="vmax-chip-row">
                            <button type="button" className="vmax-secondary" onClick={applyAutomaticConfig}>Auto configure</button>
                            {presets.map((preset) => (
                              <button type="button" className="vmax-secondary" key={preset.id}
                                aria-pressed={preset.id === activePresetId}
                                data-recommended={preset.id === recommended?.id || undefined}
                                title={preset.id === recommended?.id ? `Best for this PC: ${recommended.reason}` : preset.summary}
                                onClick={() => applyPreset(preset.id)}>{preset.name}{preset.id === recommended?.id && <span className="vmax-best-dot" aria-label="Best for this PC" />}</button>
                            ))}
                          </div>
                        </div>
                        <div className="vmax-row">
                          <span><strong><label htmlFor="vmax-dashboard-framerate">Target FPS</label></strong><small>{config.network.protocol === "auto" ? "Constant FPS is always on in Auto" : `Constant FPS is ${config.video.constantFps ? "on" : "off"}`}</small></span>
                          <div className="vmax-chip-row">
                            <select id="vmax-dashboard-framerate" value={config.video.framerate} onChange={(event) => {
                              const fps = STREAM_FRAMERATES.find((candidate) => String(candidate) === event.target.value);
                              if (fps) updateVideo({ framerate: fps });
                            }}>
                              {STREAM_FRAMERATES.map((fps) => <option key={fps} value={fps}>{fps} FPS</option>)}
                            </select>
                            {config.network.protocol !== "auto" && <button type="button" className="vmax-secondary" aria-pressed={config.video.constantFps}
                              onClick={() => updateVideo({ constantFps: !config.video.constantFps })}>
                              Constant FPS
                            </button>}
                          </div>
                        </div>
                        <div className="vmax-row vmax-row-stack">
                          <span className="vmax-inline"><strong><label htmlFor="vmax-dashboard-bitrate">Bitrate</label></strong><span className="tabular-nums">{config.video.bitrateMbps} Mbps</span></span>
                          <input id="vmax-dashboard-bitrate" type="range" min={1} max={MAX_STREAM_BITRATE_MBPS} value={config.video.bitrateMbps} onChange={(event) => updateVideo({ bitrateMbps: Number(event.target.value) })} />
                        </div>
                      </fieldset>
                      <p className="vmax-section-label">Tools</p>
                      <div className="vmax-chip-row">
                        <HostSetup disabled={isSessionActive || busy} />
                        <button type="button" className="vmax-secondary" disabled={busy || isSessionActive} onClick={async () => {
                          setUiError(null);
                          setBusy(true);
                          try { await invoke("restart_as_administrator"); }
                          catch (error) { setUiError(String(error)); }
                          finally { setBusy(false); }
                        }}>Restart as administrator</button>
                        <button type="button" className="vmax-secondary" disabled={busy || isSessionActive} onClick={() => void handleToggleRelay()}>{relayStatus.running ? "Stop local relay" : "Start local relay"}</button>
                      </div>
                    </>
                  )}
                  {relayListNote && joinTab === "discover" && <p className="vmax-status">{relayListNote}</p>}
                </div>
              </details>}
            </section>
          </main>
          )}
          </div>
        </div>
      )}
      {qrOpen && <QrScanner onClose={() => setQrOpen(false)} onInvite={(invite) => {
        setQrOpen(false);
        setInviteInput(invite);
        if (!busy && !isSessionActive) void handleJoin(undefined, false, { code: invite });
      }} />}
      <SettingsModal
        open={settingsOpen}
        initialTab={settingsTab}
        onClose={() => setSettingsOpen(false)}
        config={config}
        onUpdateVideo={updateVideo}
        onUpdateAudio={updateAudio}
        onUpdateNetwork={updateNetwork}
        onUpdateCustomization={updateCustomization}
        onReset={resetConfig}
        presets={presets}
        activePresetId={activePresetId}
        onApplyPreset={applyPreset}
        onSavePreset={savePreset}
        onDeletePreset={deletePreset}
        onAutomaticConfig={applyAutomaticConfig}
        onLongDistanceConfig={applyLongDistanceConfig}
        buildVersion={buildVersion}
        appearancePanel={
          <div className="vmax-form">
            <div className="vmax-looks" aria-label="Quick looks">
              {PRESETS.map((preset) => (
                <button type="button" key={preset.id} className="vmax-look" data-look={preset.id} aria-pressed={appearance.preset === preset.id}
                  onClick={() => setAppearance({ ...appearance, ...preset.values, preset: preset.id })}>
                  <span
                    className="vmax-look-swatch"
                    aria-hidden="true"
                    style={{
                      ["--look-accent" as string]: preset.values.accent,
                      ["--look-base" as string]: BASE_THEMES.find((t) => t.id === preset.values.base)?.colors.base,
                    }}
                  />
                  <strong>{preset.name}</strong>
                  <small>{preset.note}</small>
                </button>
              ))}
            </div>
            <button type="button" className="vmax-primary" disabled={view === "streaming"} onClick={() => { setSettingsOpen(false); setPage("appearance"); }}>
              <Palette size={16} /> Open Appearance Studio
            </button>
          </div>
        }
        updatePanel={
          <UpdatePanel version={buildVersion} state={{
            update,
            checking: updateChecking,
            installing: updateInstalling,
            checkedAt: updateCheckedAt,
            error: updateError,
            automatic: autoUpdate,
            sessionActive: isSessionActive,
            onCheck: () => void checkForUpdate(),
            onAutomatic: (on) => { setAutoUpdate(on); storeFlag("vmax.autoUpdateOff", !on); },
            onInstall: () => void installUpdate(),
            onRestart: restartToUpdate,
          }} />
        }
        accountPanel={
          <AccountPanel
            account={account}
            onAccountChange={refreshAccount}
            profile={friendsState.profile}
            onProfile={friendsState.setProfile}
            avatar={localAvatar}
            onAvatar={handleAvatarChange}
            badge={friendsState.profile?.badge ?? null}
            isAdmin={friendsState.isAdmin}
            onOpenAdmin={() => { setSettingsOpen(false); setPage("admin"); }}
            devices={accountDevices}
            devicesError={accountDevicesError}
            thisDeviceId={thisDevice.current}
            isReady={deviceReady}
            onRefreshDevices={() => void refreshAccountDevices()}
            canHost={canHost}
            alwaysAvailable={alwaysAvailable}
            onAlwaysAvailable={setAlwaysOn}
            network={config.network}
            onUpdateNetwork={updateNetwork}
          />
        }
        savedConnections={
          <SavedConnectionsPanel
            saved={saved}
            endpoint={signalingUrl.trim() || DEFAULT_SIGNALING_URL}
            peerRole={telemetry.peer_savable && isConnected
              ? telemetry.role === "host" ? "client" : "host"
              : null}
            canHost={canHost}
            canConnect={!busy && !isSessionActive && view === "lobby"}
            paused={autoSuspended}
            friendAccess={friendAccess}
            onUpdate={updateSavedConnections}
            onSelect={(endpoint) => {
              chooseSignalingUrl(endpoint);
              setSettingsOpen(false);
            }}
            onConnect={(host) => {
              setSettingsOpen(false);
              void handleJoin(host);
            }}
            onRequest={(host) => {
              setPage("friends");
              setMode("join");
              setSettingsOpen(false);
              void requestFriendAccess(host);
            }}
            onResume={() => {
              setAutomaticAttempts(0);
              setAutoSuspended(false);
              setSettingsOpen(false);
            }}
          />
        }
      />
    </>
  );
}

export default App;

