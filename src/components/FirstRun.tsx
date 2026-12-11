import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";

interface FirstRunProps {
  canHost: boolean;
  onDone: (signedIn: boolean, alwaysAvailable: boolean) => void;
}

/** First launch: sign in with Google to reach your own devices without codes, or skip. */
export function FirstRun({ canHost, onDone }: FirstRunProps) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [alwaysAvailable, setAlwaysAvailable] = useState(canHost);

  async function signIn() {
    setBusy(true);
    setError(null);
    try {
      await invoke("sync_google_sign_in");
      onDone(true, canHost && alwaysAvailable);
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="fixed inset-0 z-[90] flex items-center justify-center bg-black/80 p-4" role="dialog" aria-modal="true" aria-labelledby="vmax-first-run-title">
      <div className="w-full max-w-md rounded-2xl border border-zinc-800 bg-zinc-950 p-6 shadow-2xl">
        <h1 id="vmax-first-run-title" className="text-xl font-semibold text-white">Welcome to VmaX</h1>
        <p className="mt-2 text-sm text-zinc-400">
          Sign in with the same Google account on your PCs and phone and they find each other: no invite link or QR code needed.
        </p>
        {canHost && (
          <label className="mt-4 flex items-start gap-3 text-sm text-zinc-300">
            <input type="checkbox" className="mt-1" checked={alwaysAvailable} disabled={busy}
              onChange={(event) => setAlwaysAvailable(event.target.checked)} />
            <span>Keep this PC always available to my devices<small className="block text-xs text-zinc-500">It starts hosting when VmaX opens, so your other devices connect instantly.</small></span>
          </label>
        )}
        <div className="mt-6 grid gap-2">
          <button type="button" className="vmax-primary" disabled={busy} onClick={() => void signIn()}>
            {busy ? "Waiting for Google in your browser…" : "Sign in with Google"}
          </button>
          <button type="button" className="vmax-secondary" disabled={busy} onClick={() => onDone(false, false)}>
            Skip for now
          </button>
        </div>
        {error && <p role="alert" className="mt-3 text-xs text-red-400">{error}</p>}
        <p className="mt-4 text-xs text-zinc-500">You can sign in later in Settings → Relay → Account sync. VmaX works fully without an account.</p>
      </div>
    </div>
  );
}
