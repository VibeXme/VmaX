import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";

export function HostSetup({ disabled }: { disabled: boolean }) {
  const [pending, setPending] = useState(false);
  const [status, setStatus] = useState("");
  async function run(command: string) {
    setPending(true);
    setStatus("Checking controller setup…");
    try {
      const result = await invoke<string>(command);
      setStatus(result);
    } catch (error) { setStatus(String(error)); }
    finally { setPending(false); }
  }
  return <div className="contents">
      {[["controller_driver_status", "Check controller driver"], ["install_controller_driver", "Install controller driver"]].map(([command, label]) =>
        <button key={command} type="button" disabled={disabled || pending} onClick={() => void run(command)} className="vmax-secondary">{label}</button>)}
    <p role="status" aria-live="polite" className="vmax-status basis-full empty:hidden">{status}</p>
  </div>;
}
