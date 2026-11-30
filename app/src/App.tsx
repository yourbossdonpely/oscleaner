import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  isPermissionGranted,
  requestPermission,
  sendNotification,
} from "@tauri-apps/plugin-notification";
import "./App.css";

interface ScanNode {
  name: string;
  path: string;
  size: number;
  files: number;
  dirs: number;
  errors: number;
  largest: FileEntry[];
  oldest: FileEntry[];
  children: ScanNode[];
}

interface FileEntry {
  name: string;
  path: string;
  size: number;
  modified: number;
}

interface DupGroup {
  hash: string;
  size: number;
  files: string[];
}

interface DupReport {
  groups: DupGroup[];
  errors: number;
}

interface TrashItem {
  path: string;
  ok: boolean;
  error: string;
}

interface TrashReport {
  results: TrashItem[];
  trashed: number;
  failed: number;
}

interface Roots {
  roots: string[];
  home: string;
  temp: string;
  os: string;
}

interface OrphanEntry {
  name: string;
  path: string;
  size: number;
}

interface OrphanReport {
  orphans: OrphanEntry[];
  totalBytes: number;
  scanned: number;
  referenced: number;
}

interface RemnantEntry {
  name: string;
  path: string;
  size: number;
}

interface RemnantReport {
  emptyDirs: RemnantEntry[];
  staleFiles: RemnantEntry[];
  errors: number;
}

interface LeftoverEntry {
  name: string;
  path: string;
  detail: string;
}

interface LeftoverReport {
  broken: LeftoverEntry[];
  candidates: LeftoverEntry[];
}

interface DriverEntry {
  published: string;
  original: string;
  provider: string;
  className: string;
  version: string;
  size: number;
  superseded: boolean;
}

interface DriverReport {
  drivers: DriverEntry[];
  totalBytes: number;
  storeBytes: number;
}

interface AppxEntry {
  name: string;
  fullName: string;
  version: string;
  size: number;
  provisioned: boolean;
  blocked: string;
}

interface AppxReport {
  apps: AppxEntry[];
  totalBytes: number;
}

interface AppUpdate {
  name: string;
  id: string;
  version: string;
  available: string;
  source: string;
}

interface UpdateScan {
  manager: string;
  updates: AppUpdate[];
  note: string;
}

interface UpdateResult {
  id: string;
  ok: boolean;
  message: string;
}

interface DownloadEntry {
  name: string;
  path: string;
  size: number;
  modified: number;
  ageDays: number;
  kind: string;
}

interface DownloadReport {
  dir: string;
  entries: DownloadEntry[];
  totalBytes: number;
  errors: number;
  truncated: boolean;
}

interface StartupEntry {
  id: string;
  name: string;
  command: string;
  location: string;
  enabled: boolean;
  needsAdmin: boolean;
}

interface StartupReport {
  entries: StartupEntry[];
  note: string;
}

interface ContainerImage {
  id: string;
  repository: string;
  tag: string;
  size: number;
  sizeText: string;
  used: boolean;
  dangling: boolean;
}

interface ContainerReport {
  engine: string;
  images: ContainerImage[];
  reclaimable: number;
  note: string;
}

interface SimilarFile {
  path: string;
  size: number;
}

interface SimilarGroup {
  hash: string;
  files: SimilarFile[];
}

interface SimilarReport {
  dir: string;
  groups: SimilarGroup[];
  scanned: number;
  errors: number;
  truncated: boolean;
}

interface CloudRoot {
  name: string;
  path: string;
}

interface PrivacyProfile {
  browser: string;
  browserName: string;
  profile: string;
  running: boolean;
  cacheBytes: number;
  cookiesBytes: number;
  historyBytes: number;
}

interface PrivacyReport {
  profiles: PrivacyProfile[];
  note: string;
}

interface MailAttachment {
  mailbox: string;
  folder: string;
  from: string;
  subject: string;
  date: string;
  filename: string;
  size: number;
}

interface MailReport {
  attachments: MailAttachment[];
  scannedMessages: number;
  errors: number;
  mailboxes: string[];
  truncated: boolean;
  note: string;
}

type View = "care" | "disk" | "clutter" | "monitors" | "orphans" | "sweep" | "drivers" | "appx" | "component" | "leftovers" | "updater" | "perf" | "downloads" | "containers" | "similar" | "cloud" | "privacy" | "mail" | "about";

function fmtBytes(n: number): string {
  if (!Number.isFinite(n) || n < 0) return "—";
  if (n < 1024) return `${n} B`;
  const units = ["KB", "MB", "GB", "TB", "PB"];
  let v = n / 1024;
  let u = 0;
  while (v >= 1024 && u < units.length - 1) {
    v /= 1024;
    u++;
  }
  return `${v.toFixed(v >= 100 ? 0 : 1)} ${units[u]}`;
}

function fmtInt(n: number): string {
  return n.toLocaleString("en-US");
}

function fmtDate(secs: number): string {
  if (!secs || secs < 0) return "—";
  const d = new Date(secs * 1000);
  return Number.isNaN(d.getTime()) ? "—" : d.toLocaleDateString();
}

function errText(e: unknown): string {
  return typeof e === "string" ? e : String(e);
}

function hue(s: string): number {
  let h = 0;
  for (let i = 0; i < s.length; i++) h = (h * 31 + s.charCodeAt(i)) >>> 0;
  return h % 360;
}

const REPO = "https://github.com/yourbossdonpely/oscleaner";

const THEMES: Record<View, string> = {
  care: "theme-care",
  disk: "theme-disk",
  clutter: "theme-clutter",
  monitors: "theme-monitors",
  orphans: "theme-orphans",
  sweep: "theme-sweep",
  drivers: "theme-drivers",
  appx: "theme-appx",
  component: "theme-component",
  leftovers: "theme-leftovers",
  updater: "theme-updater",
  perf: "theme-perf",
  downloads: "theme-downloads",
  containers: "theme-containers",
  similar: "theme-similar",
  cloud: "theme-cloud",
  privacy: "theme-privacy",
  mail: "theme-mail",
  about: "theme-about",
};

function Titlebar() {
  const win = getCurrentWindow();
  return (
    <div className="titlebar" data-tauri-drag-region>
      <img src="/icon.png" alt="" draggable={false} />
      <span>OS Cleaner</span>
      <div className="winbtns">
        <button onClick={() => win.minimize().catch(() => {})} aria-label="Minimize">
          —
        </button>
        <button onClick={() => win.toggleMaximize().catch(() => {})} aria-label="Maximize">
          ⛶
        </button>
        <button className="x" onClick={() => win.close().catch(() => {})} aria-label="Close">
          ✕
        </button>
      </div>
    </div>
  );
}

export default function App() {
  const [view, setView] = useState<View>("care");
  const [dark, setDark] = useState<boolean>(() => {
    try {
      return localStorage.getItem("oc-theme") === "dark";
    } catch {
      return false;
    }
  });
  function toggleDark() {
    setDark((d) => {
      const n = !d;
      try {
        localStorage.setItem("oc-theme", n ? "dark" : "light");
      } catch {
        /* private mode: don't persist */
      }
      return n;
    });
  }

  // Low-disk nudges, once per drive per session. Never breaks the app.
  const nudged = useRef<Set<string>>(new Set());
  useEffect(() => {
    async function check() {
      try {
        const s = await invoke<SysStats>("system_stats");
        for (const d of s.disks) {
          if (d.total <= 0) continue;
          const freePct = (d.free / d.total) * 100;
          if (freePct < 10 && !nudged.current.has(d.mount)) {
            nudged.current.add(d.mount);
            let ok = false;
            try {
              ok = await isPermissionGranted();
              if (!ok) ok = (await requestPermission()) === "granted";
            } catch {
              ok = false;
            }
            if (!ok) return;
            await sendNotification({
              title: "Disk space low",
              body: `${d.mount} is ${(100 - freePct).toFixed(0)}% full — ${fmtBytes(d.free)} free. Open Disk Insight to see what's eating it.`,
            });
          }
        }
      } catch {
        /* offline-safe */
      }
    }
    const t = setInterval(() => void check(), 60000);
    void check();
    return () => clearInterval(t);
  }, []);
  return (
    <div className={`app ${THEMES[view]}${dark ? " dark" : ""}`}>
      <Titlebar />
      <div className="body">
      <aside className="side">
        <div className="brand">
          <img src="/icon.png" alt="OS Cleaner" />
          <div>
            <div className="bt">OS Cleaner</div>
            <div className="bs">BY DON PELY</div>
          </div>
        </div>
        <nav className="nav">
          <div className="cap">CARE</div>
          <NavBtn id="care" view={view} setView={setView} label="Smart Care" icon="✦" />
          <div className="cap">INSIGHT</div>
          <NavBtn id="disk" view={view} setView={setView} label="Disk Insight" icon="▦" />
          <NavBtn id="clutter" view={view} setView={setView} label="My Clutter" icon="⧉" />
          <NavBtn id="monitors" view={view} setView={setView} label="Monitors" icon="◉" />
          <div className="cap">MODULES</div>
          <NavBtn id="orphans" view={view} setView={setView} label="Installer Orphans" icon="▤" />
          <NavBtn id="sweep" view={view} setView={setView} label="Remnant Sweep" icon="❖" />
          <NavBtn id="drivers" view={view} setView={setView} label="Stale Drivers" icon="⚙" />
          <NavBtn id="appx" view={view} setView={setView} label="AppX Cleanup" icon="▣" />
          <NavBtn id="component" view={view} setView={setView} label="Component Store" icon="⬢" />
          <NavBtn id="leftovers" view={view} setView={setView} label="App Leftovers" icon="◧" />
          <NavBtn id="updater" view={view} setView={setView} label="App Updater" icon="⬆" />
          <NavBtn id="perf" view={view} setView={setView} label="Performance" icon="⚡" />
          <NavBtn id="downloads" view={view} setView={setView} label="Downloads" icon="⬇" />
          <NavBtn id="containers" view={view} setView={setView} label="Containers" icon="◈" />
          <NavBtn id="similar" view={view} setView={setView} label="Similar Images" icon="❏" />
          <NavBtn id="cloud" view={view} setView={setView} label="Cloud Folders" icon="☁" />
          <NavBtn id="privacy" view={view} setView={setView} label="Privacy" icon="☂" />
          <NavBtn id="mail" view={view} setView={setView} label="Mail Attachments" icon="✉" />
          <div className="cap">APP</div>
          <NavBtn id="about" view={view} setView={setView} label="About" icon="ⓘ" />
        </nav>
        <div className="sidefoot">
          <span>v0.12.0 · mail</span>
          <button className="themebtn" onClick={toggleDark} title="Toggle dark mode">
            {dark ? "☀" : "◐"}
          </button>
        </div>
      </aside>
      <main className="main">
        {view === "care" && <SmartCare />}
        {view === "disk" && <DiskInsight />}
        {view === "clutter" && <MyClutter />}
        {view === "monitors" && <MonitorsScreen />}
        {view === "orphans" && <OrphansScreen />}
        {view === "sweep" && <SweepScreen />}
        {view === "drivers" && <DriversScreen />}
        {view === "appx" && <AppxScreen />}
        {view === "component" && <ComponentScreen />}
        {view === "leftovers" && <LeftoversScreen />}
        {view === "updater" && <UpdaterScreen />}
        {view === "perf" && <PerfScreen />}
        {view === "downloads" && <DownloadsScreen />}
        {view === "containers" && <ContainersScreen />}
        {view === "similar" && <SimilarScreen />}
        {view === "cloud" && <CloudScreen />}
        {view === "privacy" && <PrivacyScreen />}
        {view === "mail" && <MailScreen />}
        {view === "about" && <About />}
      </main>
      </div>
    </div>
  );
}

function NavBtn(props: {
  id: View;
  view: View;
  setView: (v: View) => void;
  label: string;
  icon: string;
}) {
  return (
    <button
      className={"navbtn" + (props.view === props.id ? " active" : "")}
      onClick={() => props.setView(props.id)}
    >
      <span className="ni">{props.icon}</span>
      {props.label}
    </button>
  );
}

function useRoots(def: (r: Roots) => string) {
  const [roots, setRoots] = useState<Roots>({ roots: [], home: "", temp: "", os: "" });
  const [path, setPath] = useState("");
  useEffect(() => {
    invoke<Roots>("list_roots")
      .then((r) => {
        setRoots(r);
        setPath((p) => p || def(r));
      })
      .catch(() => {});
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  return { roots, path, setPath };
}

function RootPills(props: { roots: Roots; path: string; setPath: (p: string) => void }) {
  const all = props.roots.home
    ? [...props.roots.roots, props.roots.home]
    : props.roots.roots;
  if (all.length === 0) return null;
  return (
    <div className="roots">
      {all.map((r) => (
        <button
          key={r}
          className={"pill" + (props.path === r ? " on" : "")}
          onClick={() => props.setPath(r)}
          title={r}
        >
          {r}
        </button>
      ))}
    </div>
  );
}

function Stat(props: { label: string; value: string }) {
  return (
    <div className="stat">
      <div className="sv">{props.value}</div>
      <div className="sl">{props.label}</div>
    </div>
  );
}

interface DiskStat {
  mount: string;
  total: number;
  free: number;
}

interface SysStats {
  cpu: number;
  memUsed: number;
  memTotal: number;
  disks: DiskStat[];
}

function MonitorsScreen() {
  const [stats, setStats] = useState<SysStats | null>(null);
  const [error, setError] = useState("");

  useEffect(() => {
    let alive = true;
    async function poll() {
      try {
        const s = await invoke<SysStats>("system_stats");
        if (alive) {
          setStats(s);
          setError("");
        }
      } catch (e) {
        if (alive) setError(errText(e));
      }
    }
    void poll();
    const t = setInterval(() => void poll(), 2000);
    return () => {
      alive = false;
      clearInterval(t);
    };
  }, []);

  const memPct =
    stats && stats.memTotal > 0 ? (stats.memUsed / stats.memTotal) * 100 : 0;

  return (
    <div>
      <div className="topbar">
        <div>
          <h1>Monitors</h1>
          <p>Live CPU, memory, and disk — refreshed every 2 seconds.</p>
        </div>
        <span className="vtag">v0.7</span>
      </div>
      {error !== "" && <div className="err">{error}</div>}
      <div className="cols">
        <div className="card">
          <h2>CPU</h2>
          <div className="bigpct">{stats ? `${stats.cpu.toFixed(1)}%` : "—"}</div>
          <span className="topbar-track">
            <i style={{ width: `${Math.min(100, Math.max(0, stats?.cpu ?? 0))}%` }} />
          </span>
        </div>
        <div className="card">
          <h2>Memory</h2>
          <div className="bigpct">
            {stats ? fmtBytes(stats.memUsed) : "—"}
            <span className="muted"> of {stats ? fmtBytes(stats.memTotal) : "—"}</span>
          </div>
          <span className="topbar-track">
            <i style={{ width: `${memPct}%` }} />
          </span>
        </div>
      </div>
      <div className="card">
        <h2>Disks</h2>
        {!stats && <p className="muted">Reading…</p>}
        {stats?.disks.map((d) => {
          const used = d.total > d.free ? d.total - d.free : 0;
          const pct = d.total > 0 ? (used / d.total) * 100 : 0;
          return (
            <div key={d.mount} className="toprow">
              <span className="topname" title={d.mount}>
                {d.mount}
              </span>
              <span className="topbar-track">
                <i style={{ width: `${Math.max(2, pct)}%` }} />
              </span>
              <span className="topsize">{fmtBytes(d.free)} free</span>
            </div>
          );
        })}
      </div>
      <div className="card note">
        A tray icon lives in your system tray: click it to bring OS Cleaner
        back, right-click for Show, Hide, and Quit.
      </div>
    </div>
  );
}

function SmartFixSection({ temp }: { temp: string }) {
  const [remnants, setRemnants] = useState<RemnantReport | null>(null);
  const [orphans, setOrphans] = useState<OrphanReport | null>(null);
  const [groups, setGroups] = useState({ remnants: true, orphans: true });
  const [confirming, setConfirming] = useState(false);
  const [rep, setRep] = useState<TrashReport | null>(null);
  const [busy, setBusy] = useState(false);
  const [scanning, setScanning] = useState(false);
  const [error, setError] = useState("");
  const elevated = useElevated();

  async function findFixes() {
    if (scanning || !temp) return;
    setScanning(true);
    setError("");
    try {
      const r = await invoke<RemnantReport>("scan_remnants", {
        options: { root: temp, minAgeDays: 7 },
      });
      setRemnants(r);
      try {
        setOrphans(await invoke<OrphanReport>("scan_installer_orphans"));
      } catch {
        setOrphans(null);
      }
    } catch (e) {
      setError(errText(e));
    } finally {
      setScanning(false);
    }
  }

  const remPaths = remnants
    ? [...remnants.emptyDirs, ...remnants.staleFiles].map((e) => e.path)
    : [];
  const orphPaths = (orphans?.orphans ?? []).map((o) => o.path);
  const remBytes = (remnants ? [...remnants.emptyDirs, ...remnants.staleFiles] : []).reduce(
    (s, e) => s + e.size,
    0
  );
  const useRem = groups.remnants && remPaths.length > 0;
  const useOrph = groups.orphans && orphPaths.length > 0 && elevated === true;
  const fixBytes = (useRem ? remBytes : 0) + (useOrph ? orphans?.totalBytes ?? 0 : 0);
  const fixPaths = [...(useRem ? remPaths : []), ...(useOrph ? orphPaths : [])];

  async function doFix() {
    if (busy) return;
    setBusy(true);
    try {
      const results: TrashItem[] = [];
      let trashed = 0;
      let failed = 0;
      if (useRem) {
        const r = await invoke<TrashReport>("trash_delete", { paths: remPaths });
        results.push(...r.results);
        trashed += r.trashed;
        failed += r.failed;
      }
      if (useOrph) {
        const r = await invoke<TrashReport>("backup_orphans", { paths: orphPaths });
        results.push(...r.results);
        trashed += r.trashed;
        failed += r.failed;
      }
      setRep({ results, trashed, failed });
      const r = await invoke<RemnantReport>("scan_remnants", {
        options: { root: temp, minAgeDays: 7 },
      });
      setRemnants(r);
      try {
        setOrphans(await invoke<OrphanReport>("scan_installer_orphans"));
      } catch {
        /* keep stale list on error */
      }
    } catch (e) {
      setError(errText(e));
      setConfirming(false);
    } finally {
      setBusy(false);
    }
  }

  function closeModal() {
    setConfirming(false);
    setRep(null);
  }

  return (
    <div className="card">
      <h2>Smart Fix — one click</h2>
      <p className="muted" style={{ marginTop: 0 }}>
        Week-old temp leftovers go to the trash; installer orphans move to
        backup first. You approve everything before anything moves.
      </p>
      {!remnants && !orphans && (
        <button
          className="btn primary"
          onClick={() => void findFixes()}
          disabled={scanning || !temp}
        >
          {scanning ? "Finding fixes…" : "Find fixes"}
        </button>
      )}
      {error !== "" && <div className="err">{error}</div>}
      {(remnants || orphans) && (
        <>
          <label className="fixgroup">
            <input
              type="checkbox"
              className="check"
              checked={groups.remnants}
              onChange={() => setGroups((g) => ({ ...g, remnants: !g.remnants }))}
            />
            <span>
              <b>{remPaths.length} temp leftovers ({fmtBytes(remBytes)})</b>
              <span className="muted"> — empty folders and week-old temps → trash</span>
            </span>
          </label>
          {orphans && (
            <label className="fixgroup">
              <input
                type="checkbox"
                className="check"
                checked={groups.orphans && elevated === true}
                disabled={elevated !== true}
                onChange={() => setGroups((g) => ({ ...g, orphans: !g.orphans }))}
              />
              <span>
                <b>
                  {orphPaths.length} installer orphans ({fmtBytes(orphans.totalBytes)})
                </b>
                <span className="muted">
                  {elevated === true
                    ? " — move to backup first"
                    : " — needs administrator (see Installer Orphans)"}
                </span>
              </span>
            </label>
          )}
          <div className="btnrow">
            <button
              className="btn primary"
              disabled={(!useRem && !useOrph) || busy}
              onClick={() => {
                setRep(null);
                setConfirming(true);
              }}
            >
              Fix all
            </button>
          </div>
        </>
      )}
      {confirming && (
        <ConfirmModal
          paths={fixPaths}
          bytes={fixBytes}
          busy={busy}
          report={rep}
          action="fix"
          onConfirm={() => void doFix()}
          onClose={closeModal}
        />
      )}
    </div>
  );
}

function SmartCare() {
  const { roots, path, setPath } = useRoots((r) => r.home || r.roots[0] || "");
  const [scan, setScan] = useState<ScanNode | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  async function runScan() {
    if (!path || busy) return;
    setBusy(true);
    setError("");
    setScan(null);
    try {
      const node = await invoke<ScanNode>("scan_dir", { path });
      setScan(node);
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(false);
    }
  }

  const top = scan
    ? [...scan.children].sort((a, b) => b.size - a.size).slice(0, 8)
    : [];
  const maxTop = top.length > 0 ? top[0].size : 1;

  return (
    <div>
      <div className="heroband">
        <img src="/icon.png" alt="" className="heroicon" draggable={false} />
        <div className="herotext">
          <h1>Smart Care</h1>
          <p>One scan for everything — junk, clutter, and space hogs.</p>
        </div>
        <span className="vtag">v0.7</span>
      </div>
      <div className="card hero">
        <div className="scanrow">
          <input
            className="pathinput"
            value={path}
            onChange={(e) => setPath(e.target.value)}
            placeholder="Folder to scan…"
            spellCheck={false}
          />
          <button
            className="btn primary"
            onClick={runScan}
            disabled={busy || !path}
          >
            {busy ? "Scanning…" : "Scan"}
          </button>
        </div>
        <RootPills roots={roots} path={path} setPath={setPath} />
        {busy && (
          <div className="loading">
            <span className="spin" />
            Walking files{path ? ` under ${path}` : ""}…
          </div>
        )}
        {error !== "" && <div className="err">{error}</div>}
      </div>
      {scan && (
        <>
          <div className="stats">
            <Stat label="Total size" value={fmtBytes(scan.size)} />
            <Stat label="Files" value={fmtInt(scan.files)} />
            <Stat label="Folders" value={fmtInt(scan.dirs)} />
            <Stat label="Unreadable" value={fmtInt(scan.errors)} />
          </div>
          <div className="card">
            <h2>Largest folders</h2>
            {top.length === 0 && (
              <p className="muted">No subfolders found.</p>
            )}
            {top.map((t) => (
              <div key={t.path} className="toprow">
                <span className="topname" title={t.path}>
                  {t.name}
                </span>
                <span className="topbar-track">
                  <i
                    style={{
                      width: `${Math.max(2, (t.size / maxTop) * 100)}%`,
                    }}
                  />
                </span>
                <span className="topsize">{fmtBytes(t.size)}</span>
              </div>
            ))}
          </div>
          <div className="card note">
            Scan results are read-only. For one-click cleanup, use Smart Fix below.
          </div>
        </>
      )}
      <SmartFixSection temp={roots.temp} />
    </div>
  );
}

interface RowState {
  node: ScanNode;
  depth: number;
  parent: number;
}

function DiskInsight() {
  const { roots, path, setPath } = useRoots((r) => r.roots[0] || r.home || "");
  const [root, setRoot] = useState<ScanNode | null>(null);
  const [expanded, setExpanded] = useState<Record<string, ScanNode[]>>({});
  const [loading, setLoading] = useState<Record<string, boolean>>({});
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [tab, setTab] = useState<"table" | "map">("table");

  async function runScan() {
    if (!path || busy) return;
    setBusy(true);
    setError("");
    setRoot(null);
    setExpanded({});
    try {
      const node = await invoke<ScanNode>("scan_dir", { path });
      setRoot(node);
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(false);
    }
  }

  async function toggle(node: ScanNode) {
    if (expanded[node.path]) {
      const c = { ...expanded };
      delete c[node.path];
      setExpanded(c);
      return;
    }
    if (node.children.length > 0) {
      setExpanded((e) => ({ ...e, [node.path]: node.children }));
      return;
    }
    if (node.dirs === 0) return;
    setLoading((l) => ({ ...l, [node.path]: true }));
    try {
      const full = await invoke<ScanNode>("scan_dir", { path: node.path });
      setExpanded((e) => ({ ...e, [node.path]: full.children }));
    } catch (e) {
      setError(errText(e));
    } finally {
      setLoading((l) => {
        const c = { ...l };
        delete c[node.path];
        return c;
      });
    }
  }

  function rows(): RowState[] {
    const out: RowState[] = [];
    function walk(nodes: ScanNode[], depth: number, parentSize: number) {
      for (const n of nodes) {
        out.push({ node: n, depth, parent: parentSize });
        const kids = expanded[n.path];
        if (kids) walk(kids, depth + 1, n.size);
      }
    }
    if (root) {
      out.push({ node: root, depth: 0, parent: root.size });
      walk(root.children, 1, root.size);
    }
    return out;
  }

  return (
    <div>
      <div className="topbar">
        <div>
          <h1>Disk Insight</h1>
          <p>Browse folders by real size — table or treemap.</p>
        </div>
        <span className="vtag">v0.7</span>
      </div>
      <div className="card hero">
        <div className="scanrow">
          <input
            className="pathinput"
            value={path}
            onChange={(e) => setPath(e.target.value)}
            placeholder="Folder to scan…"
            spellCheck={false}
          />
          <button
            className="btn primary"
            onClick={runScan}
            disabled={busy || !path}
          >
            {busy ? "Scanning…" : "Scan"}
          </button>
        </div>
        <RootPills roots={roots} path={path} setPath={setPath} />
        {busy && (
          <div className="loading">
            <span className="spin" />
            Walking files{path ? ` under ${path}` : ""}…
          </div>
        )}
        {error !== "" && <div className="err">{error}</div>}
      </div>
      {root && (
        <>
          <div className="tabs">
            <button
              className={tab === "table" ? "tab on" : "tab"}
              onClick={() => setTab("table")}
            >
              Table
            </button>
            <button
              className={tab === "map" ? "tab on" : "tab"}
              onClick={() => setTab("map")}
            >
              Treemap
            </button>
          </div>
          {tab === "table" ? (
            <div className="card tablecard">
              <table className="dtable">
                <thead>
                  <tr>
                    <th>Name</th>
                    <th className="num">Size</th>
                    <th className="num">Files</th>
                    <th className="num">% of parent</th>
                  </tr>
                </thead>
                <tbody>
                  {rows().map(({ node, depth, parent }) => (
                    <tr key={node.path}>
                      <td>
                        <span style={{ paddingLeft: depth * 22 }}>
                          {node.dirs > 0 ? (
                            <button
                              className="twisty"
                              onClick={() => void toggle(node)}
                              aria-label="expand"
                            >
                              {depth === 0 || expanded[node.path] ? "▾" : "▸"}
                            </button>
                          ) : (
                            <span className="twisty" />
                          )}
                          <span className="fname" title={node.path}>
                            {loading[node.path] ? "… " : ""}
                            {node.name}
                          </span>
                        </span>
                      </td>
                      <td className="num">{fmtBytes(node.size)}</td>
                      <td className="num">{fmtInt(node.files)}</td>
                      <td className="num">
                        {parent > 0
                          ? `${((node.size / parent) * 100).toFixed(1)}%`
                          : "—"}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          ) : (
            <div className="card">
              <TreemapView key={root.path} root={root} />
            </div>
          )}
        </>
      )}
    </div>
  );
}

interface TmRect {
  node: ScanNode;
  x: number;
  y: number;
  w: number;
  h: number;
}

function treemapLayout(nodes: ScanNode[], W: number, H: number): TmRect[] {
  const total = nodes.reduce((s, n) => s + n.size, 0) || 1;
  const items = nodes
    .map((n) => ({ node: n, area: (n.size / total) * W * H }))
    .filter((i) => i.area > 0)
    .sort((a, b) => b.area - a.area);
  const rects: TmRect[] = [];
  let row: typeof items = [];
  let x = 0;
  let y = 0;
  let w = W;
  let h = H;
  const worst = (r: typeof items, side: number): number => {
    if (r.length === 0) return Infinity;
    const s = r.reduce((a, b) => a + b.area, 0);
    const mx = Math.max(...r.map((i) => i.area));
    const mn = Math.min(...r.map((i) => i.area));
    if (mn <= 0 || s <= 0) return Infinity;
    return Math.max((side * side * mx) / (s * s), (s * s) / (side * side * mn));
  };
  const layoutRow = () => {
    const s = row.reduce((a, b) => a + b.area, 0);
    if (s <= 0) {
      row = [];
      return;
    }
    if (w >= h) {
      const rh = s / w;
      let cx = x;
      for (const it of row) {
        const cw = it.area / rh;
        rects.push({ node: it.node, x: cx, y, w: cw, h: rh });
        cx += cw;
      }
      y += rh;
      h -= rh;
    } else {
      const cw = s / h;
      let cy = y;
      for (const it of row) {
        const rh = it.area / cw;
        rects.push({ node: it.node, x, y: cy, w: cw, h: rh });
        cy += rh;
      }
      x += cw;
      w -= cw;
    }
    row = [];
  };
  for (const it of items) {
    const side = Math.min(w, h);
    if (row.length > 0 && worst([...row, it], side) > worst(row, side)) {
      layoutRow();
    }
    row.push(it);
  }
  layoutRow();
  return rects;
}

function TreemapView({ root }: { root: ScanNode }) {
  const [trail, setTrail] = useState<ScanNode[]>([root]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const current = trail[trail.length - 1];

  async function drill(node: ScanNode) {
    if (node.dirs === 0 || busy) return;
    setBusy(true);
    setError("");
    try {
      const full = await invoke<ScanNode>("scan_dir", { path: node.path });
      setTrail((t) => [...t, full]);
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(false);
    }
  }

  const rects = treemapLayout(current.children, 1000, 600);
  return (
    <div>
      {trail.length > 1 && (
        <div className="crumbs">
          {trail.map((t, i) => (
            <span key={t.path}>
              {i > 0 && <span className="sep">›</span>}
              {i < trail.length - 1 ? (
                <button
                  className="crumb"
                  onClick={() => setTrail(trail.slice(0, i + 1))}
                >
                  {t.name}
                </button>
              ) : (
                <b>{t.name}</b>
              )}
            </span>
          ))}
          {busy && <span className="muted"> loading…</span>}
        </div>
      )}
      {error !== "" && <div className="err">{error}</div>}
      {rects.length === 0 && (
        <p className="muted">Nothing to map at this level.</p>
      )}
      <svg className="treemap" viewBox="0 0 1000 600" role="img">
        {rects.map((r) => (
          <g key={r.node.path}>
            <title>{`${r.node.path} — ${fmtBytes(r.node.size)}`}</title>
            <rect
              x={r.x + 1}
              y={r.y + 1}
              width={Math.max(0, r.w - 2)}
              height={Math.max(0, r.h - 2)}
              rx={6}
              fill={`hsl(${hue(r.node.name)} 70% 60%)`}
              className={r.node.dirs > 0 ? "tmrect" : "tmrect leaf"}
              onClick={() => void drill(r.node)}
            />
            {r.w > 90 && r.h > 44 && (
              <text x={r.x + 10} y={r.y + 26} className="tmtitle">
                {r.node.name.slice(0, Math.max(4, Math.floor(r.w / 10)))}
              </text>
            )}
            {r.w > 90 && r.h > 66 && (
              <text x={r.x + 10} y={r.y + 46} className="tmsize">
                {fmtBytes(r.node.size)}
              </text>
            )}
          </g>
        ))}
      </svg>
    </div>
  );
}

function FileTable({
  files,
  showDate,
  selected,
  onToggle,
}: {
  files: FileEntry[];
  showDate: boolean;
  selected: Set<string>;
  onToggle: (path: string) => void;
}) {
  const shown = files.slice(0, 25);
  return (
    <div>
      <table className="dtable">
        <thead>
          <tr>
            <th className="checkcol" />
            <th>Name</th>
            <th className="num">Size</th>
            {showDate && <th className="num">Modified</th>}
          </tr>
        </thead>
        <tbody>
          {shown.map((f) => (
            <tr key={f.path} className={selected.has(f.path) ? "picked" : ""}>
              <td>
                <input
                  type="checkbox"
                  className="check"
                  checked={selected.has(f.path)}
                  onChange={() => onToggle(f.path)}
                  aria-label={`Select ${f.name}`}
                />
              </td>
              <td>
                <span className="fname" title={f.path}>
                  {f.name}
                </span>
              </td>
              <td className="num">{fmtBytes(f.size)}</td>
              {showDate && <td className="num">{fmtDate(f.modified)}</td>}
            </tr>
          ))}
        </tbody>
      </table>
      {files.length > shown.length && (
        <p className="muted small">
          Showing {shown.length} of {files.length}.
        </p>
      )}
      {files.length === 0 && <p className="muted">No files found.</p>}
    </div>
  );
}

function ReviewBar(props: {
  count: number;
  bytes: number;
  cta: string;
  onReview: () => void;
  onClear: () => void;
}) {
  if (props.count === 0) return null;
  return (
    <div className="reviewbar">
      <span>
        <b>{props.count}</b> selected · {fmtBytes(props.bytes)}
      </span>
      <button className="btn primary" onClick={props.onReview}>
        {props.cta}
      </button>
      <button className="linkbtn" onClick={props.onClear}>
        Clear
      </button>
    </div>
  );
}

const ACTION_COPY = {
  trash: {
    title: "Move to trash?",
    blurb:
      "They will be moved to the recycle bin — recoverable, never permanently deleted.",
    confirm: (n: number) => `Move ${n} to trash`,
  },
  backup: {
    title: "Move to backup?",
    blurb:
      "They will be moved to the backup folder. Restore them any time below.",
    confirm: (n: number) => `Move ${n} to backup`,
  },
  restore: {
    title: "Restore from backup?",
    blurb: "They will be moved back to their original folder.",
    confirm: (n: number) => `Restore ${n}`,
  },
  remove: {
    title: "Remove these apps?",
    blurb: "They will be uninstalled for your user account. System and framework packages can never be selected.",
    confirm: (n: number) => `Remove ${n}`,
  },
  fix: {
    title: "Apply Smart Fix?",
    blurb: "Temp leftovers go to the trash; installer orphans move to backup first. Everything stays recoverable.",
    confirm: (n: number) => `Fix ${n}`,
  },
  cleanup: {
    title: "Run component cleanup?",
    blurb:
      "Windows will clean its update component store with StartComponentCleanup. Takes several minutes. No ResetBase: installed updates stay uninstallable.",
    confirm: () => "Run cleanup",
  },
  undriver: {
    title: "Remove these drivers?",
    blurb: "Windows will uninstall them via pnputil. In-use drivers are never listed, and anything removed can come back via Windows Update.",
    confirm: (n: number) => `Remove ${n}`,
  },
  unlist: {
    title: "Remove these entries?",
    blurb: "Each key is exported to a .reg backup first, then removed. Only uninstall keys can ever be touched.",
    confirm: (n: number) => `Remove ${n}`,
  },
};

function ConfirmModal(props: {
  paths: string[];
  bytes: number;
  busy: boolean;
  report: TrashReport | null;
  action: "trash" | "backup" | "restore" | "remove" | "cleanup" | "fix" | "undriver" | "unlist";
  onConfirm: () => void;
  onClose: () => void;
}) {
  return (
    <div className="overlay" onClick={props.busy ? undefined : props.onClose}>
      <div className="modal" onClick={(e) => e.stopPropagation()}>
        {props.report === null ? (
          <>
            <h2>{ACTION_COPY[props.action].title}</h2>
            {props.action !== "cleanup" && (
              <p className="muted">
                {props.paths.length} files ({fmtBytes(props.bytes)}).{" "}
                {ACTION_COPY[props.action].blurb}
              </p>
            )}
            {props.action === "cleanup" && (
              <p className="muted">{ACTION_COPY[props.action].blurb}</p>
            )}
            {props.action !== "cleanup" && (
            <div className="modallist">
              {props.paths.map((p) => (
                <div key={p} className="modpath" title={p}>
                  {p}
                </div>
              ))}
            </div>
            )}
            <div className="modalbtns">
              <button className="btn" onClick={props.onClose} disabled={props.busy}>
                Cancel
              </button>
              <button
                className={
                  props.action === "trash" ||
                  props.action === "remove" ||
                  props.action === "undriver" ||
                  props.action === "unlist"
                    ? "btn danger"
                    : "btn primary"
                }
                onClick={props.onConfirm}
                disabled={props.busy}
              >
                {props.busy ? "Working…" : ACTION_COPY[props.action].confirm(props.paths.length)}
              </button>
            </div>
          </>
        ) : (
          <>
            <h2>
              {props.report.failed === 0 ? "Done" : "Finished with errors"}
            </h2>
            <p className="muted">
              {props.action === "cleanup"
                ? "Windows reported success."
                : `${props.report.trashed} moved, ${props.report.failed} failed.`}
            </p>
            {props.action === "cleanup" && props.report.results[0]?.error !== "" && (
              <pre className="logout">{props.report.results[0]?.error}</pre>
            )}
            <div className="modallist">
              {props.report.results.map((r) => (
                <div
                  key={r.path}
                  className={r.ok ? "modok" : "moderr"}
                  title={r.ok ? r.path : `${r.path} — ${r.error}`}
                >
                  {r.ok ? "✓ " : "✗ "}
                  {r.path}
                </div>
              ))}
            </div>
            <div className="modalbtns">
              <button className="btn primary" onClick={props.onClose}>
                Close
              </button>
            </div>
          </>
        )}
      </div>
    </div>
  );
}

function MyClutter() {
  const { roots, path, setPath } = useRoots((r) => r.home || r.roots[0] || "");
  const [scan, setScan] = useState<ScanNode | null>(null);
  const [dups, setDups] = useState<DupReport | null>(null);
  const [busy, setBusy] = useState<"scan" | "dups" | "trash" | null>(null);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [confirming, setConfirming] = useState(false);
  const [report, setReport] = useState<TrashReport | null>(null);
  const [error, setError] = useState("");

  async function runScan() {
    if (!path || busy) return;
    setBusy("scan");
    setError("");
    setScan(null);
    setDups(null);
    try {
      const node = await invoke<ScanNode>("scan_dir", { path });
      setScan(node);
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(null);
    }
  }

  async function runDups() {
    if (!path || busy) return;
    setBusy("dups");
    setError("");
    setDups(null);
    try {
      const report = await invoke<DupReport>("find_duplicates", { path });
      setDups(report);
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(null);
    }
  }

  function toggle(path: string) {
    setSelected((s) => {
      const c = new Set(s);
      if (c.has(path)) c.delete(path);
      else c.add(path);
      return c;
    });
  }

  function sizeOf(path: string): number {
    for (const f of scan?.largest ?? []) if (f.path === path) return f.size;
    for (const f of scan?.oldest ?? []) if (f.path === path) return f.size;
    for (const g of dups?.groups ?? []) {
      if (g.files.includes(path)) return g.size;
    }
    return 0;
  }

  const selPaths = [...selected];
  const selBytes = selPaths.reduce((s, p) => s + sizeOf(p), 0);

  async function doTrash() {
    if (selPaths.length === 0 || busy) return;
    setBusy("trash");
    try {
      const rep = await invoke<TrashReport>("trash_delete", { paths: selPaths });
      setReport(rep);
      const gone = new Set(rep.results.filter((r) => r.ok).map((r) => r.path));
      if (gone.size > 0) {
        setScan((s) =>
          s === null
            ? s
            : {
                ...s,
                largest: s.largest.filter((f) => !gone.has(f.path)),
                oldest: s.oldest.filter((f) => !gone.has(f.path)),
              }
        );
        setDups((d) =>
          d === null
            ? d
            : {
                ...d,
                groups: d.groups
                  .map((g) => ({ ...g, files: g.files.filter((f) => !gone.has(f)) }))
                  .filter((g) => g.files.length > 1),
              }
        );
      }
    } catch (e) {
      setError(errText(e));
      setConfirming(false);
    } finally {
      setBusy(null);
    }
  }

  function closeModal() {
    setConfirming(false);
    setReport(null);
    setSelected(new Set());
  }

  const waste =
    dups?.groups.reduce((s, g) => s + g.size * (g.files.length - 1), 0) ?? 0;

  return (
    <div>
      <div className="topbar">
        <div>
          <h1>My Clutter</h1>
          <p>Large files, old files, and true duplicates by content hash.</p>
        </div>
        <span className="vtag">v0.7</span>
      </div>
      <div className="card hero">
        <div className="scanrow">
          <input
            className="pathinput"
            value={path}
            onChange={(e) => setPath(e.target.value)}
            placeholder="Folder to scan…"
            spellCheck={false}
          />
          <button
            className="btn primary"
            onClick={runScan}
            disabled={busy !== null || !path}
          >
            {busy === "scan" ? "Scanning…" : "Scan"}
          </button>
          <button
            className="btn"
            onClick={runDups}
            disabled={busy !== null || !path}
            title="Hash-based duplicate detection (slower)"
          >
            {busy === "dups" ? "Hashing…" : "Find duplicates"}
          </button>
        </div>
        <RootPills roots={roots} path={path} setPath={setPath} />
        {busy !== null && (
          <div className="loading">
            <span className="spin" />
            {busy === "scan" ? "Walking files" : "Hashing candidate files"}
            {path ? ` under ${path}` : ""}…
          </div>
        )}
        {error !== "" && <div className="err">{error}</div>}
      </div>
      {scan && (
        <div className="cols">
          <div className="card">
            <h2>Largest files</h2>
            <FileTable files={scan.largest} showDate={false} selected={selected} onToggle={toggle} />
          </div>
          <div className="card">
            <h2>Oldest files</h2>
            <FileTable files={scan.oldest} showDate={true} selected={selected} onToggle={toggle} />
          </div>
        </div>
      )}
      {dups && (
        <div className="card">
          <h2>
            Duplicate files{" "}
            {dups.groups.length > 0 && (
              <span className="muted">· {fmtBytes(waste)} reclaimable</span>
            )}
          </h2>
          {dups.groups.length === 0 && (
            <p className="muted">No duplicates found.</p>
          )}
          {dups.groups.slice(0, 50).map((g) => (
            <div key={g.hash} className="dupgroup">
              <div className="duphead">
                {fmtBytes(g.size)} × {g.files.length}{" "}
                <span className="muted">({g.hash.slice(0, 12)}…)</span>
              </div>
              {g.files.map((f) => (
                <label key={f} className="dupfile" title={f}>
                  <input
                    type="checkbox"
                    className="check"
                    checked={selected.has(f)}
                    onChange={() => toggle(f)}
                  />
                  <span className="dupname">{f}</span>
                </label>
              ))}
            </div>
          ))}
          <div className="card note" style={{ marginTop: 14, marginBottom: 0 }}>
            Tick files anywhere on this page, review the list, and move them
            to the recycle bin — recoverable, never a silent delete.
          </div>
        </div>
      )}
      {!confirming && (
        <ReviewBar
          count={selPaths.length}
          bytes={selBytes}
          cta="Review & delete"
        onReview={() => {
          setReport(null);
          setConfirming(true);
        }}
        onClear={() => setSelected(new Set())}
        />
      )}
      {confirming && (
        <ConfirmModal
          paths={selPaths}
          bytes={selBytes}
          busy={busy === "trash"}
          report={report}
          action="trash"
          onConfirm={() => void doTrash()}
          onClose={closeModal}
        />
      )}
    </div>
  );
}

function useElevated() {
  const [elevated, setElevated] = useState<boolean | null>(null);
  useEffect(() => {
    invoke<boolean>("is_elevated")
      .then(setElevated)
      .catch(() => setElevated(false));
  }, []);
  return elevated;
}

function AdminBanner(props: { onRestart: () => void; busy: boolean }) {
  return (
    <div className="card banner">
      <div>
        <b>Administrator rights needed.</b>
        <span className="muted">
          {" "}This module touches system folders. Scanning works now; moving
          files needs an elevated restart.
        </span>
      </div>
      <button className="btn primary" onClick={props.onRestart} disabled={props.busy}>
        {props.busy ? "Restarting…" : "Restart as administrator"}
      </button>
    </div>
  );
}

function OrphansScreen() {
  const elevated = useElevated();
  const [report, setReport] = useState<OrphanReport | null>(null);
  const [backup, setBackup] = useState<FileEntry[]>([]);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [selBackup, setSelBackup] = useState<Set<string>>(new Set());
  const [confirming, setConfirming] = useState<null | "backup" | "restore">(null);
  const [rep, setRep] = useState<TrashReport | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [unsupported, setUnsupported] = useState(false);

  async function refresh() {
    const r = await invoke<OrphanReport>("scan_installer_orphans");
    setReport(r);
    const b = await invoke<FileEntry[]>("list_orphan_backup").catch(
      () => [] as FileEntry[]
    );
    setBackup(b);
  }

  async function runScan() {
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      await refresh();
    } catch (e) {
      const msg = errText(e);
      if (msg.includes("Windows only")) setUnsupported(true);
      else setError(msg);
    } finally {
      setBusy(false);
    }
  }

  async function goElevated() {
    setBusy(true);
    try {
      await invoke("restart_elevated");
      await getCurrentWindow().close();
    } catch (e) {
      setError(errText(e));
      setBusy(false);
    }
  }

  function toggle(set: Set<string>, apply: (s: Set<string>) => void, path: string) {
    const c = new Set(set);
    if (c.has(path)) c.delete(path);
    else c.add(path);
    apply(c);
  }

  const selPaths = [...selected];
  const selBytes = selPaths.reduce((s, p) => {
    const f = report?.orphans.find((o) => o.path === p);
    return s + (f?.size ?? 0);
  }, 0);
  const selBakPaths = [...selBackup];
  const selBakBytes = selBakPaths.reduce((s, p) => {
    const f = backup.find((o) => o.path === p);
    return s + (f?.size ?? 0);
  }, 0);

  async function doBackup() {
    if (selPaths.length === 0 || busy) return;
    setBusy(true);
    try {
      const r = await invoke<TrashReport>("backup_orphans", { paths: selPaths });
      setRep(r);
      await refresh();
    } catch (e) {
      setError(errText(e));
      setConfirming(null);
    } finally {
      setBusy(false);
    }
  }

  async function doRestore() {
    if (selBakPaths.length === 0 || busy) return;
    setBusy(true);
    try {
      const r = await invoke<TrashReport>("restore_orphans", { paths: selBakPaths });
      setRep(r);
      await refresh();
    } catch (e) {
      setError(errText(e));
      setConfirming(null);
    } finally {
      setBusy(false);
    }
  }

  function closeModal() {
    setConfirming(null);
    setRep(null);
    setSelected(new Set());
    setSelBackup(new Set());
  }

  return (
    <div>
      <div className="topbar">
        <div>
          <h1>Installer Orphans</h1>
          <p>Cached installers nothing references — move to backup first.</p>
        </div>
        <span className="vtag">v0.7</span>
      </div>
      {unsupported ? (
        <div className="card note">
          This module reads the Windows installer cache, so it only runs on
          Windows.
        </div>
      ) : (
        <>
          {elevated === false && (
            <AdminBanner onRestart={() => void goElevated()} busy={busy} />
          )}
          <div className="card hero">
            <div className="scanrow">
              <button className="btn primary" onClick={() => void runScan()} disabled={busy}>
                {busy ? "Scanning…" : "Scan installer cache"}
              </button>
            </div>
            {error !== "" && <div className="err">{error}</div>}
          </div>
          {report && (
            <>
              <div className="stats">
                <Stat label="Orphaned" value={fmtBytes(report.totalBytes)} />
                <Stat label="Orphan files" value={fmtInt(report.orphans.length)} />
                <Stat label="Cached files" value={fmtInt(report.scanned)} />
                <Stat label="Referenced" value={fmtInt(report.referenced)} />
              </div>
              <div className="card tablecard">
                <h2>Orphans — select to back up</h2>
                {report.orphans.length === 0 ? (
                  <p className="muted">No orphans. The cache is fully referenced.</p>
                ) : (
                  <table className="dtable">
                    <thead>
                      <tr>
                        <th className="checkcol" />
                        <th>Name</th>
                        <th className="num">Size</th>
                      </tr>
                    </thead>
                    <tbody>
                      {report.orphans.map((o) => (
                        <tr key={o.path} className={selected.has(o.path) ? "picked" : ""}>
                          <td>
                            <input
                              type="checkbox"
                              className="check"
                              checked={selected.has(o.path)}
                              onChange={() => toggle(selected, setSelected, o.path)}
                              aria-label={`Select ${o.name}`}
                            />
                          </td>
                          <td>
                            <span className="fname" title={o.path}>
                              {o.name}
                            </span>
                          </td>
                          <td className="num">{fmtBytes(o.size)}</td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                )}
              </div>
              {selected.size > 0 && (
                <ReviewBar
                  count={selPaths.length}
                  bytes={selBytes}
                  cta="Review & back up"
                  onReview={() => {
                    setRep(null);
                    setConfirming("backup");
                  }}
                  onClear={() => setSelected(new Set())}
                />
              )}
              <div className="card">
                <h2>Backup folder</h2>
                {backup.length === 0 ? (
                  <p className="muted">Nothing backed up yet.</p>
                ) : (
                  <table className="dtable">
                    <thead>
                      <tr>
                        <th className="checkcol" />
                        <th>Name</th>
                        <th className="num">Size</th>
                      </tr>
                    </thead>
                    <tbody>
                      {backup.map((f) => (
                        <tr key={f.path} className={selBackup.has(f.path) ? "picked" : ""}>
                          <td>
                            <input
                              type="checkbox"
                              className="check"
                              checked={selBackup.has(f.path)}
                              onChange={() => toggle(selBackup, setSelBackup, f.path)}
                              aria-label={`Select ${f.name}`}
                            />
                          </td>
                          <td>
                            <span className="fname" title={f.path}>
                              {f.name}
                            </span>
                          </td>
                          <td className="num">{fmtBytes(f.size)}</td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                )}
                {selBackup.size > 0 && (
                  <div className="btnrow">
                    <button
                      className="btn primary"
                      onClick={() => {
                        setRep(null);
                        setConfirming("restore");
                      }}
                    >
                      Restore {selBackup.size} from backup
                    </button>
                  </div>
                )}
              </div>
            </>
          )}
          {confirming !== null && (
            <ConfirmModal
              action={confirming}
              paths={confirming === "backup" ? selPaths : selBakPaths}
              bytes={confirming === "backup" ? selBytes : selBakBytes}
              busy={busy}
              report={rep}
              onConfirm={() => void (confirming === "backup" ? doBackup() : doRestore())}
              onClose={closeModal}
            />
          )}
        </>
      )}
    </div>
  );
}

function SweepScreen() {
  const { roots, path, setPath } = useRoots((r) => r.temp || r.home || r.roots[0] || "");
  const [days, setDays] = useState("30");
  const [rep, setRep] = useState<RemnantReport | null>(null);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [confirming, setConfirming] = useState(false);
  const [report, setReport] = useState<TrashReport | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  async function runScan() {
    if (!path || busy) return;
    setBusy(true);
    setError("");
    setRep(null);
    try {
      const n = Math.max(0, parseInt(days, 10) || 0);
      const r = await invoke<RemnantReport>("scan_remnants", {
        options: { root: path, minAgeDays: n },
      });
      setRep(r);
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(false);
    }
  }

  function toggle(path: string) {
    setSelected((s) => {
      const c = new Set(s);
      if (c.has(path)) c.delete(path);
      else c.add(path);
      return c;
    });
  }

  const selPaths = [...selected];
  const selBytes = selPaths.reduce((s, p) => {
    const a = rep?.emptyDirs.find((e) => e.path === p);
    if (a) return s + a.size;
    const b = rep?.staleFiles.find((e) => e.path === p);
    return s + (b?.size ?? 0);
  }, 0);

  async function doTrash() {
    if (selPaths.length === 0 || busy) return;
    setBusy(true);
    try {
      const r = await invoke<TrashReport>("trash_delete", { paths: selPaths });
      setReport(r);
      const gone = new Set(r.results.filter((x) => x.ok).map((x) => x.path));
      if (gone.size > 0) {
        setRep((d) =>
          d === null
            ? d
            : {
                ...d,
                emptyDirs: d.emptyDirs.filter((e) => !gone.has(e.path)),
                staleFiles: d.staleFiles.filter((e) => !gone.has(e.path)),
              }
        );
      }
    } catch (e) {
      setError(errText(e));
      setConfirming(false);
    } finally {
      setBusy(false);
    }
  }

  function closeModal() {
    setConfirming(false);
    setReport(null);
    setSelected(new Set());
  }

  function remnantTable(entries: RemnantEntry[], showSize: boolean) {
    if (entries.length === 0) return <p className="muted">None found.</p>;
    return (
      <table className="dtable">
        <thead>
          <tr>
            <th className="checkcol" />
            <th>Name</th>
            {showSize && <th className="num">Size</th>}
          </tr>
        </thead>
        <tbody>
          {entries.slice(0, 100).map((e) => (
            <tr key={e.path} className={selected.has(e.path) ? "picked" : ""}>
              <td>
                <input
                  type="checkbox"
                  className="check"
                  checked={selected.has(e.path)}
                  onChange={() => toggle(e.path)}
                  aria-label={`Select ${e.name}`}
                />
              </td>
              <td>
                <span className="fname" title={e.path}>
                  {e.name}
                </span>
              </td>
              {showSize && <td className="num">{fmtBytes(e.size)}</td>}
            </tr>
          ))}
        </tbody>
      </table>
    );
  }

  return (
    <div>
      <div className="topbar">
        <div>
          <h1>Remnant Sweep</h1>
          <p>Empty folders and stale temp files — preview, then trash.</p>
        </div>
        <span className="vtag">v0.7</span>
      </div>
      <div className="card hero">
        <div className="scanrow">
          <input
            className="pathinput"
            value={path}
            onChange={(e) => setPath(e.target.value)}
            placeholder="Folder to sweep…"
            spellCheck={false}
          />
          <button className="btn primary" onClick={() => void runScan()} disabled={busy || !path}>
            {busy ? "Sweeping…" : "Sweep"}
          </button>
        </div>
        <div className="agerow">
          Temp files older than
          <input
            className="ageinput"
            value={days}
            onChange={(e) => setDays(e.target.value)}
            inputMode="numeric"
            aria-label="Minimum age in days"
          />
          days (.tmp, .log, .bak)
        </div>
        <RootPills roots={roots} path={path} setPath={setPath} />
        {busy && (
          <div className="loading">
            <span className="spin" />
            Sweeping{path ? ` ${path}` : ""}…
          </div>
        )}
        {error !== "" && <div className="err">{error}</div>}
      </div>
      {rep && (
        <div className="cols">
          <div className="card">
            <h2>Empty folders ({rep.emptyDirs.length})</h2>
            {remnantTable(rep.emptyDirs, false)}
          </div>
          <div className="card">
            <h2>Stale temp files ({rep.staleFiles.length})</h2>
            {remnantTable(rep.staleFiles, true)}
          </div>
        </div>
      )}
      {!confirming && (
        <ReviewBar
          count={selPaths.length}
          bytes={selBytes}
          cta="Review & delete"
          onReview={() => {
            setReport(null);
            setConfirming(true);
          }}
          onClear={() => setSelected(new Set())}
        />
      )}
      {confirming && (
        <ConfirmModal
          paths={selPaths}
          bytes={selBytes}
          busy={busy}
          report={report}
          action="trash"
          onConfirm={() => void doTrash()}
          onClose={closeModal}
        />
      )}
    </div>
  );
}

function DriversScreen() {
  const [report, setReport] = useState<DriverReport | null>(null);
  const [active, setActive] = useState<Set<string>>(new Set());
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [confirming, setConfirming] = useState(false);
  const [rep, setRep] = useState<TrashReport | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [unsupported, setUnsupported] = useState(false);
  const elevated = useElevated();

  async function runScan() {
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      setReport(await invoke<DriverReport>("scan_drivers"));
      try {
        const a = await invoke<string[]>("active_drivers");
        setActive(new Set(a.map((s) => s.toLowerCase())));
      } catch {
        setActive(new Set());
      }
      setSelected(new Set());
    } catch (e) {
      const msg = errText(e);
      if (msg.includes("Windows only")) setUnsupported(true);
      else setError(msg);
    } finally {
      setBusy(false);
    }
  }

  const flagged = report?.drivers.filter((d) => d.superseded) ?? [];
  const flaggedBytes = flagged.reduce((s, d) => s + d.size, 0);
  const isActive = (pub: string) => active.has(pub.toLowerCase());

  function toggle(pub: string) {
    setSelected((s) => {
      const c = new Set(s);
      if (c.has(pub)) c.delete(pub);
      else c.add(pub);
      return c;
    });
  }

  const selPaths = [...selected];
  const selBytes = selPaths.reduce((s, p) => {
    const f = report?.drivers.find((d) => d.published === p);
    return s + (f?.size ?? 0);
  }, 0);

  async function doRemove() {
    if (selPaths.length === 0 || busy) return;
    setBusy(true);
    try {
      const r = await invoke<TrashReport>("remove_drivers", { published: selPaths });
      setRep(r);
      const r2 = await invoke<DriverReport>("scan_drivers");
      setReport(r2);
    } catch (e) {
      setError(errText(e));
      setConfirming(false);
    } finally {
      setBusy(false);
    }
  }

  function closeModal() {
    setConfirming(false);
    setRep(null);
    setSelected(new Set());
  }

  async function goElevated() {
    setBusy(true);
    try {
      await invoke("restart_elevated");
      await getCurrentWindow().close();
    } catch (e) {
      setError(errText(e));
      setBusy(false);
    }
  }

  return (
    <div>
      <div className="topbar">
        <div>
          <h1>Stale Drivers</h1>
          <p>Third-party driver packages by size — oldest per device flagged.</p>
        </div>
        <span className="vtag">v0.7</span>
      </div>
      {unsupported ? (
        <div className="card note">
          This module reads the Windows driver store, so it only runs on
          Windows.
        </div>
      ) : (
        <>
          {elevated === false && (
            <AdminBanner onRestart={() => void goElevated()} busy={busy} />
          )}
          <div className="card hero">
            <div className="scanrow">
              <button className="btn primary" onClick={() => void runScan()} disabled={busy}>
                {busy ? "Reading…" : "List driver packages"}
              </button>
            </div>
            {error !== "" && <div className="err">{error}</div>}
          </div>
          {report && (
            <>
              <div className="stats">
                <Stat label="Driver store" value={fmtBytes(report.storeBytes)} />
                <Stat label="Packages" value={fmtInt(report.drivers.length)} />
                <Stat label="Likely superseded" value={fmtInt(flagged.length)} />
                <Stat label="Reclaimable" value={fmtBytes(flaggedBytes)} />
              </div>
              <div className="card tablecard">
                <table className="dtable">
                  <thead>
                    <tr>
                      <th className="checkcol" />
                      <th>Published</th>
                      <th>Provider</th>
                      <th>Class</th>
                      <th>Version</th>
                      <th className="num">Size</th>
                      <th>Status</th>
                    </tr>
                  </thead>
                  <tbody>
                    {report.drivers.map((d) => {
                      const activeNow = isActive(d.published);
                      const removable = d.superseded && !activeNow;
                      return (
                        <tr
                          key={d.published}
                          className={selected.has(d.published) ? "picked" : ""}
                        >
                          <td>
                            {removable ? (
                              <input
                                type="checkbox"
                                className="check"
                                checked={selected.has(d.published)}
                                onChange={() => toggle(d.published)}
                                aria-label={`Select ${d.published}`}
                              />
                            ) : (
                              <span className="muted" title={activeNow ? "In use by attached hardware" : "Newest for its device"}>
                                ⊘
                              </span>
                            )}
                          </td>
                          <td>
                            <span className="fname" title={d.original}>
                              {d.published}
                            </span>
                          </td>
                          <td>{d.provider}</td>
                          <td>{d.className}</td>
                          <td>{d.version}</td>
                          <td className="num">{fmtBytes(d.size)}</td>
                          <td>
                            {activeNow ? (
                              <span className="badge">in use</span>
                            ) : d.superseded ? (
                              <span className="badge warn">superseded?</span>
                            ) : (
                              <span className="muted">current</span>
                            )}
                          </td>
                        </tr>
                      );
                    })}
                  </tbody>
                </table>
              </div>
              <div className="card note">
                Only superseded packages that are NOT in use can be selected —
                and the backend re-verifies at removal time. Removed drivers
                can be reinstalled via Windows Update.
              </div>
              {!confirming && (
                <ReviewBar
                  count={selPaths.length}
                  bytes={selBytes}
                  cta="Review & remove"
                  onReview={() => {
                    setRep(null);
                    setConfirming(true);
                  }}
                  onClear={() => setSelected(new Set())}
                />
              )}
              {confirming && (
                <ConfirmModal
                  paths={selPaths}
                  bytes={selBytes}
                  busy={busy}
                  report={rep}
                  action="undriver"
                  onConfirm={() => void doRemove()}
                  onClose={closeModal}
                />
              )}
            </>
          )}
        </>
      )}
    </div>
  );
}

function AppxScreen() {
  const [report, setReport] = useState<AppxReport | null>(null);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [confirming, setConfirming] = useState(false);
  const [rep, setRep] = useState<TrashReport | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [unsupported, setUnsupported] = useState(false);

  async function runScan() {
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      setReport(await invoke<AppxReport>("scan_appx"));
    } catch (e) {
      const msg = errText(e);
      if (msg.includes("Windows only")) setUnsupported(true);
      else setError(msg);
    } finally {
      setBusy(false);
    }
  }

  function toggle(full: string) {
    setSelected((s) => {
      const c = new Set(s);
      if (c.has(full)) c.delete(full);
      else c.add(full);
      return c;
    });
  }

  const selPaths = [...selected];
  const selBytes = selPaths.reduce((s, p) => {
    const f = report?.apps.find((a) => a.fullName === p);
    return s + (f?.size ?? 0);
  }, 0);

  async function doRemove() {
    if (selPaths.length === 0 || busy) return;
    setBusy(true);
    try {
      const r = await invoke<TrashReport>("remove_appx", { packages: selPaths });
      setRep(r);
      const gone = new Set(r.results.filter((x) => x.ok).map((x) => x.path));
      if (gone.size > 0) {
        setReport((prev) =>
          prev === null
            ? prev
            : { ...prev, apps: prev.apps.filter((a) => !gone.has(a.fullName)) }
        );
      }
    } catch (e) {
      setError(errText(e));
      setConfirming(false);
    } finally {
      setBusy(false);
    }
  }

  function closeModal() {
    setConfirming(false);
    setRep(null);
    setSelected(new Set());
  }

  return (
    <div>
      <div className="topbar">
        <div>
          <h1>AppX Cleanup</h1>
          <p>Store apps by size — system packages can never be selected.</p>
        </div>
        <span className="vtag">v0.7</span>
      </div>
      {unsupported ? (
        <div className="card note">
          This module manages Windows Store apps, so it only runs on Windows.
        </div>
      ) : (
        <>
          <div className="card hero">
            <div className="scanrow">
              <button className="btn primary" onClick={() => void runScan()} disabled={busy}>
                {busy ? "Listing…" : "List installed apps"}
              </button>
            </div>
            {error !== "" && <div className="err">{error}</div>}
          </div>
          {report && (
            <>
              <div className="stats">
                <Stat label="Installed size" value={fmtBytes(report.totalBytes)} />
                <Stat label="Apps" value={fmtInt(report.apps.length)} />
                <Stat
                  label="Blocked"
                  value={fmtInt(report.apps.filter((a) => a.blocked !== "").length)}
                />
              </div>
              <div className="card tablecard">
                <table className="dtable">
                  <thead>
                    <tr>
                      <th className="checkcol" />
                      <th>Name</th>
                      <th>Version</th>
                      <th className="num">Size</th>
                      <th>Status</th>
                    </tr>
                  </thead>
                  <tbody>
                    {report.apps.map((a) => (
                      <tr key={a.fullName} className={selected.has(a.fullName) ? "picked" : ""}>
                        <td>
                          {a.blocked !== "" ? (
                            <span className="muted" title={a.blocked}>
                              ⊘
                            </span>
                          ) : (
                            <input
                              type="checkbox"
                              className="check"
                              checked={selected.has(a.fullName)}
                              onChange={() => toggle(a.fullName)}
                              aria-label={`Select ${a.name}`}
                            />
                          )}
                        </td>
                        <td>
                          <span className="fname" title={a.fullName}>
                            {a.name}
                          </span>
                        </td>
                        <td>{a.version}</td>
                        <td className="num">{fmtBytes(a.size)}</td>
                        <td>
                          {a.blocked !== "" ? (
                            <span className="badge">locked</span>
                          ) : a.provisioned ? (
                            <span className="muted">provisioned</span>
                          ) : (
                            <span className="muted">—</span>
                          )}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
              {!confirming && (
                <ReviewBar
                  count={selPaths.length}
                  bytes={selBytes}
                  cta="Review & remove"
                  onReview={() => {
                    setRep(null);
                    setConfirming(true);
                  }}
                  onClear={() => setSelected(new Set())}
                />
              )}
              {confirming && (
                <ConfirmModal
                  paths={selPaths}
                  bytes={selBytes}
                  busy={busy}
                  report={rep}
                  action="remove"
                  onConfirm={() => void doRemove()}
                  onClose={closeModal}
                />
              )}
            </>
          )}
        </>
      )}
    </div>
  );
}

function ComponentScreen() {
  const elevated = useElevated();
  const [os, setOs] = useState("");
  const [rep, setRep] = useState<TrashReport | null>(null);
  const [confirming, setConfirming] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    invoke<Roots>("list_roots")
      .then((r) => setOs(r.os))
      .catch(() => {});
  }, []);

  async function goElevated() {
    setBusy(true);
    try {
      await invoke("restart_elevated");
      await getCurrentWindow().close();
    } catch (e) {
      setError(errText(e));
      setBusy(false);
    }
  }

  async function doRun() {
    if (busy) return;
    setBusy(true);
    try {
      const r = await invoke<TrashReport>("run_component_cleanup");
      setRep(r);
    } catch (e) {
      setError(errText(e));
      setConfirming(false);
    } finally {
      setBusy(false);
    }
  }

  const unsupported = os !== "" && os !== "windows";

  return (
    <div>
      <div className="topbar">
        <div>
          <h1>Component Store</h1>
          <p>Windows&apos; own cleanup, run safely — no ResetBase, no Analyze.</p>
        </div>
        <span className="vtag">v0.7</span>
      </div>
      {unsupported ? (
        <div className="card note">
          This module runs Windows DISM, so it only runs on Windows.
        </div>
      ) : (
        <>
          {elevated === false && (
            <AdminBanner onRestart={() => void goElevated()} busy={busy} />
          )}
          <div className="card hero">
            <p className="muted" style={{ marginTop: 0 }}>
              Runs <b>DISM StartComponentCleanup</b> — Microsoft&apos;s supported
              WinSxS cleanup. Takes several minutes. Update backups are kept,
              so installed updates stay uninstallable.
            </p>
            <div className="scanrow">
              <button
                className="btn primary"
                onClick={() => {
                  setRep(null);
                  setConfirming(true);
                }}
                disabled={busy || elevated !== true}
              >
                Run cleanup
              </button>
            </div>
            {error !== "" && <div className="err">{error}</div>}
          </div>
          {confirming && (
            <ConfirmModal
              paths={["Component store (WinSxS)"]}
              bytes={0}
              busy={busy}
              report={rep}
              action="cleanup"
              onConfirm={() => void doRun()}
              onClose={() => {
                setConfirming(false);
                setRep(null);
              }}
            />
          )}
        </>
      )}
    </div>
  );
}

function LeftoversScreen() {
  const [report, setReport] = useState<LeftoverReport | null>(null);
  const [selKeys, setSelKeys] = useState<Set<string>>(new Set());
  const [selDirs, setSelDirs] = useState<Set<string>>(new Set());
  const [confirming, setConfirming] = useState<null | "unlist" | "trash">(null);
  const [rep, setRep] = useState<TrashReport | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [unsupported, setUnsupported] = useState(false);

  async function runScan() {
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      setReport(await invoke<LeftoverReport>("scan_leftovers"));
    } catch (e) {
      const msg = errText(e);
      if (msg.includes("Windows only")) setUnsupported(true);
      else setError(msg);
    } finally {
      setBusy(false);
    }
  }

  function toggle(set: Set<string>, apply: (s: Set<string>) => void, path: string) {
    const c = new Set(set);
    if (c.has(path)) c.delete(path);
    else c.add(path);
    apply(c);
  }

  const keyPaths = [...selKeys];
  const dirPaths = [...selDirs];

  async function doUnlist() {
    if (keyPaths.length === 0 || busy) return;
    setBusy(true);
    try {
      const r = await invoke<TrashReport>("remove_leftover_keys", { keys: keyPaths });
      setRep(r);
      setReport(await invoke<LeftoverReport>("scan_leftovers"));
    } catch (e) {
      setError(errText(e));
      setConfirming(null);
    } finally {
      setBusy(false);
    }
  }

  async function doTrashDirs() {
    if (dirPaths.length === 0 || busy) return;
    setBusy(true);
    try {
      const r = await invoke<TrashReport>("trash_delete", { paths: dirPaths });
      setRep(r);
      setReport(await invoke<LeftoverReport>("scan_leftovers"));
    } catch (e) {
      setError(errText(e));
      setConfirming(null);
    } finally {
      setBusy(false);
    }
  }

  function closeModal() {
    setConfirming(null);
    setRep(null);
    setSelKeys(new Set());
    setSelDirs(new Set());
  }

  function entryTable(
    entries: LeftoverEntry[],
    selected: Set<string>,
    onToggle: (p: string) => void,
    empty: string
  ) {
    if (entries.length === 0) return <p className="muted">{empty}</p>;
    return (
      <table className="dtable">
        <thead>
          <tr>
            <th className="checkcol" />
            <th>Name</th>
            <th>Detail</th>
          </tr>
        </thead>
        <tbody>
          {entries.slice(0, 100).map((e) => (
            <tr key={e.path} className={selected.has(e.path) ? "picked" : ""}>
              <td>
                <input
                  type="checkbox"
                  className="check"
                  checked={selected.has(e.path)}
                  onChange={() => onToggle(e.path)}
                  aria-label={`Select ${e.name}`}
                />
              </td>
              <td>
                <span className="fname" title={e.path}>
                  {e.name}
                </span>
              </td>
              <td>
                <span className="muted small">{e.detail}</span>
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    );
  }

  return (
    <div>
      <div className="topbar">
        <div>
          <h1>App Leftovers</h1>
          <p>Broken uninstall entries and orphaned app folders.</p>
        </div>
        <span className="vtag">v0.7</span>
      </div>
      {unsupported ? (
        <div className="card note">
          This module reads Windows install records, so it only runs on
          Windows.
        </div>
      ) : (
        <>
          <div className="card hero">
            <div className="scanrow">
              <button className="btn primary" onClick={() => void runScan()} disabled={busy}>
                {busy ? "Scanning…" : "Scan for leftovers"}
              </button>
            </div>
            {error !== "" && <div className="err">{error}</div>}
          </div>
          {report && (
            <div className="cols">
              <div className="card">
                <h2>Broken uninstall entries ({report.broken.length})</h2>
                {entryTable(
                  report.broken,
                  selKeys,
                  (p) => toggle(selKeys, setSelKeys, p),
                  "None found."
                )}
                {selKeys.size > 0 && (
                  <div className="btnrow">
                    <button
                      className="btn danger"
                      onClick={() => {
                        setRep(null);
                        setConfirming("unlist");
                      }}
                    >
                      Remove {selKeys.size} entries
                    </button>
                  </div>
                )}
              </div>
              <div className="card">
                <h2>Orphaned folders ({report.candidates.length})</h2>
                {entryTable(
                  report.candidates,
                  selDirs,
                  (p) => toggle(selDirs, setSelDirs, p),
                  "None found."
                )}
                {selDirs.size > 0 && (
                  <div className="btnrow">
                    <button
                      className="btn danger"
                      onClick={() => {
                        setRep(null);
                        setConfirming("trash");
                      }}
                    >
                      Trash {selDirs.size} folders
                    </button>
                  </div>
                )}
              </div>
            </div>
          )}
          {confirming === "unlist" && (
            <ConfirmModal
              paths={keyPaths}
              bytes={0}
              busy={busy}
              report={rep}
              action="unlist"
              onConfirm={() => void doUnlist()}
              onClose={closeModal}
            />
          )}
          {confirming === "trash" && (
            <ConfirmModal
              paths={dirPaths}
              bytes={0}
              busy={busy}
              report={rep}
              action="trash"
              onConfirm={() => void doTrashDirs()}
              onClose={closeModal}
            />
          )}
        </>
      )}
    </div>
  );
}

function UpdaterScreen() {
  const [scan, setScan] = useState<UpdateScan | null>(null);
  const [sel, setSel] = useState<Set<string>>(new Set());
  const [confirming, setConfirming] = useState(false);
  const [results, setResults] = useState<UpdateResult[] | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  async function runScan() {
    if (busy) return;
    setBusy(true);
    setError("");
    setResults(null);
    setConfirming(false);
    try {
      const s = await invoke<UpdateScan>("scan_updates");
      setScan(s);
      setSel(new Set(s.updates.map((u) => u.id)));
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(false);
    }
  }

  function toggle(id: string) {
    const c = new Set(sel);
    if (c.has(id)) c.delete(id);
    else c.add(id);
    setSel(c);
  }

  function toggleAll() {
    if (!scan) return;
    if (sel.size >= scan.updates.length) setSel(new Set());
    else setSel(new Set(scan.updates.map((u) => u.id)));
  }

  async function doUpdate() {
    const ids = [...sel];
    if (ids.length === 0 || busy) return;
    setBusy(true);
    try {
      const r = await invoke<UpdateResult[]>("apply_updates", { ids });
      setResults(r);
      setConfirming(false);
      setSel(new Set());
      setScan(await invoke<UpdateScan>("scan_updates"));
    } catch (e) {
      setError(errText(e));
      setConfirming(false);
    } finally {
      setBusy(false);
    }
  }

  const names = new Map((scan?.updates ?? []).map((u) => [u.id, u.name]));
  const okCount = (results ?? []).filter((r) => r.ok).length;
  const allChecked =
    scan !== null && scan.updates.length > 0 && sel.size >= scan.updates.length;

  return (
    <div>
      <div className="topbar">
        <div>
          <h1>App Updater</h1>
          <p>Updates installed apps through the system package manager.</p>
        </div>
        <span className="vtag">v0.8</span>
      </div>
      <div className="card hero">
        <div className="scanrow">
          <button className="btn primary" onClick={() => void runScan()} disabled={busy}>
            {busy && results === null && !confirming ? "Scanning…" : "Check for updates"}
          </button>
          {scan && scan.manager !== "none" && (
            <span className="badge">via {scan.manager === "winget" ? "winget" : "Homebrew"}</span>
          )}
        </div>
        <p className="muted small">
          You approve every app first. Each update then runs that app's own
          installer, which may ask for admin approval.
        </p>
        {error !== "" && <div className="err">{error}</div>}
      </div>
      {scan && scan.manager === "none" && (
        <div className="card note">{scan.note}</div>
      )}
      {scan && scan.manager !== "none" && scan.updates.length === 0 && (
        <div className="card note">Everything is up to date. 🎉</div>
      )}
      {scan && scan.updates.length > 0 && (
        <div className="card">
          <h2>Available updates ({scan.updates.length})</h2>
          <table className="dtable">
            <thead>
              <tr>
                <th className="checkcol">
                  <input
                    type="checkbox"
                    className="check"
                    checked={allChecked}
                    onChange={toggleAll}
                    aria-label="Select all updates"
                  />
                </th>
                <th>App</th>
                <th>Installed</th>
                <th>Available</th>
                <th>Source</th>
              </tr>
            </thead>
            <tbody>
              {scan.updates.slice(0, 200).map((u, i) => (
                <tr key={`${u.id}__${i}`} className={sel.has(u.id) ? "picked" : ""}>
                  <td>
                    <input
                      type="checkbox"
                      className="check"
                      checked={sel.has(u.id)}
                      onChange={() => toggle(u.id)}
                      aria-label={`Select ${u.name}`}
                    />
                  </td>
                  <td>
                    <span className="fname" title={u.id}>
                      {u.name}
                    </span>
                  </td>
                  <td>
                    <span className="muted small">{u.version}</span>
                  </td>
                  <td>
                    <span className="fname">{u.available}</span>
                  </td>
                  <td>
                    <span className="muted small">{u.source}</span>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
          {!confirming && (
            <div className="btnrow">
              <button
                className="btn primary"
                onClick={() => {
                  setResults(null);
                  setConfirming(true);
                }}
                disabled={sel.size === 0 || busy}
              >
                Update selected ({sel.size})
              </button>
            </div>
          )}
        </div>
      )}
      {confirming && results === null && (
        <div className="card">
          <h2>Update {sel.size} apps?</h2>
          <p className="muted">
            Nothing runs until you confirm. Installers may show their own
            prompts after that.
          </p>
          <div className="modallist">
            {[...sel].map((id) => (
              <div key={id} className="modpath" title={id}>
                {names.get(id) ?? id}
              </div>
            ))}
          </div>
          <div className="modalbtns">
            <button className="btn" onClick={() => setConfirming(false)} disabled={busy}>
              Cancel
            </button>
            <button
              className="btn primary"
              onClick={() => void doUpdate()}
              disabled={busy}
            >
              {busy ? "Updating…" : `Update ${sel.size} apps`}
            </button>
          </div>
        </div>
      )}
      {results !== null && (
        <div className="card">
          <h2>
            {okCount === results.length
              ? "All updated"
              : `${okCount} updated, ${results.length - okCount} failed`}
          </h2>
          <div className="modallist">
            {results.map((r) => (
              <div
                key={r.id}
                className={r.ok ? "modok" : "moderr"}
                title={r.ok ? r.id : `${r.id} — ${r.message}`}
              >
                {r.ok ? "✓ " : "✗ "}
                {names.get(r.id) ?? r.id}
                {r.ok ? "" : ` — ${r.message}`}
              </div>
            ))}
          </div>
          <div className="btnrow">
            <button className="btn" onClick={() => setResults(null)}>
              Dismiss
            </button>
          </div>
        </div>
      )}
    </div>
  );
}

function PerfScreen() {
  const [report, setReport] = useState<StartupReport | null>(null);
  const [sel, setSel] = useState<Set<string>>(new Set());
  const [confirming, setConfirming] = useState<null | "disable" | "enable">(null);
  const [rep, setRep] = useState<TrashReport | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [dns, setDns] = useState<TrashReport | null>(null);
  const [dnsBusy, setDnsBusy] = useState(false);

  async function runScan() {
    if (busy) return;
    setBusy(true);
    setError("");
    setRep(null);
    setConfirming(null);
    try {
      setReport(await invoke<StartupReport>("scan_startup"));
      setSel(new Set());
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(false);
    }
  }

  function toggle(id: string) {
    const c = new Set(sel);
    if (c.has(id)) c.delete(id);
    else c.add(id);
    setSel(c);
  }

  const byId = new Map((report?.entries ?? []).map((e) => [e.id, e]));
  const selEnabled = [...sel].filter((id) => byId.get(id)?.enabled);
  const selDisabled = [...sel].filter((id) => !byId.get(id)?.enabled);

  async function doApply(enable: boolean) {
    const ids = enable ? selDisabled : selEnabled;
    if (ids.length === 0 || busy) return;
    setBusy(true);
    try {
      const r = await invoke<TrashReport>("set_startup_enabled", { ids, enabled: enable });
      setRep(r);
      setConfirming(null);
      setSel(new Set());
      setReport(await invoke<StartupReport>("scan_startup"));
    } catch (e) {
      setError(errText(e));
      setConfirming(null);
    } finally {
      setBusy(false);
    }
  }

  async function doFlushDns() {
    if (dnsBusy) return;
    setDnsBusy(true);
    try {
      setDns(await invoke<TrashReport>("flush_dns"));
    } catch (e) {
      setDns({
        results: [{ path: "DNS cache", ok: false, error: errText(e) }],
        trashed: 0,
        failed: 1,
      });
    } finally {
      setDnsBusy(false);
    }
  }

  const confirmIds = confirming === "enable" ? selDisabled : selEnabled;

  return (
    <div>
      <div className="topbar">
        <div>
          <h1>Performance</h1>
          <p>Startup programs and quick maintenance tasks.</p>
        </div>
        <span className="vtag">v0.9</span>
      </div>
      <div className="card hero">
        <div className="scanrow">
          <button className="btn primary" onClick={() => void runScan()} disabled={busy}>
            {busy && confirming === null ? "Scanning…" : "Scan startup programs"}
          </button>
        </div>
        <p className="muted small">
          Disabling moves the entry to a backup first — re-enable any time.
          🔒 entries need admin rights.
        </p>
        {error !== "" && <div className="err">{error}</div>}
      </div>
      {report && (
        <div className="card">
          <h2>Startup programs ({report.entries.length})</h2>
          <p className="muted small">{report.note}</p>
          {report.entries.length === 0 ? (
            <p className="muted">None found.</p>
          ) : (
            <table className="dtable">
              <thead>
                <tr>
                  <th className="checkcol" />
                  <th>Program</th>
                  <th>Location</th>
                  <th>Status</th>
                </tr>
              </thead>
              <tbody>
                {report.entries.slice(0, 200).map((e) => (
                  <tr key={e.id} className={sel.has(e.id) ? "picked" : ""}>
                    <td>
                      <input
                        type="checkbox"
                        className="check"
                        checked={sel.has(e.id)}
                        onChange={() => toggle(e.id)}
                        aria-label={`Select ${e.name}`}
                      />
                    </td>
                    <td>
                      <span className="fname" title={e.command || e.id}>
                        {e.needsAdmin ? "🔒 " : ""}
                        {e.name}
                      </span>
                      <div className="muted small" title={e.command}>
                        {e.command.length > 80 ? e.command.slice(0, 80) + "…" : e.command}
                      </div>
                    </td>
                    <td>
                      <span className="muted small">{e.location}</span>
                    </td>
                    <td>
                      {e.enabled ? (
                        <span className="badge">on</span>
                      ) : (
                        <span className="badge warn">off</span>
                      )}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
          {!confirming && (selEnabled.length > 0 || selDisabled.length > 0) && (
            <div className="btnrow">
              {selEnabled.length > 0 && (
                <button
                  className="btn danger"
                  onClick={() => {
                    setRep(null);
                    setConfirming("disable");
                  }}
                  disabled={busy}
                >
                  Disable ({selEnabled.length})
                </button>
              )}
              {selDisabled.length > 0 && (
                <button
                  className="btn primary"
                  onClick={() => {
                    setRep(null);
                    setConfirming("enable");
                  }}
                  disabled={busy}
                >
                  Re-enable ({selDisabled.length})
                </button>
              )}
            </div>
          )}
        </div>
      )}
      {confirming && (
        <div className="card">
          <h2>
            {confirming === "enable" ? "Re-enable" : "Disable"} {confirmIds.length}{" "}
            {confirmIds.length === 1 ? "entry" : "entries"}?
          </h2>
          <p className="muted">
            {confirming === "enable"
              ? "Entries are restored from the OS Cleaner backup."
              : "Entries are moved to the OS Cleaner backup first — nothing is lost."}
          </p>
          <div className="modallist">
            {confirmIds.map((id) => (
              <div key={id} className="modpath" title={id}>
                {byId.get(id)?.name ?? id}
              </div>
            ))}
          </div>
          <div className="modalbtns">
            <button className="btn" onClick={() => setConfirming(null)} disabled={busy}>
              Cancel
            </button>
            <button
              className={confirming === "enable" ? "btn primary" : "btn danger"}
              onClick={() => void doApply(confirming === "enable")}
              disabled={busy}
            >
              {busy
                ? "Working…"
                : confirming === "enable"
                  ? `Re-enable ${confirmIds.length}`
                  : `Disable ${confirmIds.length}`}
            </button>
          </div>
        </div>
      )}
      {rep !== null && (
        <div className="card">
          <h2>{rep.failed === 0 ? "Done" : "Finished with errors"}</h2>
          <div className="modallist">
            {rep.results.map((r) => (
              <div
                key={r.path}
                className={r.ok ? "modok" : "moderr"}
                title={r.ok ? r.path : `${r.path} — ${r.error}`}
              >
                {r.ok ? "✓ " : "✗ "}
                {r.path}
                {r.ok ? "" : ` — ${r.error}`}
              </div>
            ))}
          </div>
          <div className="btnrow">
            <button className="btn" onClick={() => setRep(null)}>
              Dismiss
            </button>
          </div>
        </div>
      )}
      <div className="card">
        <h2>Quick tasks</h2>
        <div className="scanrow">
          <button className="btn" onClick={() => void doFlushDns()} disabled={dnsBusy}>
            {dnsBusy ? "Flushing…" : "Flush DNS cache"}
          </button>
        </div>
        {dns !== null && (
          <div className="modallist">
            {dns.results.map((r) => (
              <div
                key={r.path}
                className={r.ok ? "modok" : "moderr"}
                aria-label={r.ok ? "DNS flush succeeded" : "DNS flush failed"}
              >
                {r.ok ? "✓ " : "✗ "}
                {r.path}
                {r.error !== "" ? ` — ${r.error}` : ""}
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}

function DownloadsScreen() {
  const [report, setReport] = useState<DownloadReport | null>(null);
  const [sel, setSel] = useState<Set<string>>(new Set());
  const [filter, setFilter] = useState<"all" | "old" | "large" | "installers">("all");
  const [confirming, setConfirming] = useState(false);
  const [rep, setRep] = useState<TrashReport | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  async function runScan() {
    if (busy) return;
    setBusy(true);
    setError("");
    setRep(null);
    setConfirming(false);
    try {
      setReport(await invoke<DownloadReport>("scan_downloads"));
      setSel(new Set());
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(false);
    }
  }

  function toggle(path: string) {
    const c = new Set(sel);
    if (c.has(path)) c.delete(path);
    else c.add(path);
    setSel(c);
  }

  const entries = report?.entries ?? [];
  const shown = entries.filter((e) => {
    if (filter === "old") return e.ageDays > 90;
    if (filter === "large") return e.size > 100 * 1024 * 1024;
    if (filter === "installers") return e.kind === "installer" || e.kind === "archive" || e.kind === "diskimage";
    return true;
  });
  const oldCount = entries.filter((e) => e.ageDays > 90).length;
  const instBytes = entries
    .filter((e) => e.kind === "installer" || e.kind === "archive" || e.kind === "diskimage")
    .reduce((a, e) => a + e.size, 0);
  const selEntries = entries.filter((e) => sel.has(e.path));
  const selBytes = selEntries.reduce((a, e) => a + e.size, 0);
  const allChecked = shown.length > 0 && shown.every((e) => sel.has(e.path));

  function toggleShown() {
    const c = new Set(sel);
    if (allChecked) for (const e of shown) c.delete(e.path);
    else for (const e of shown) c.add(e.path);
    setSel(c);
  }

  async function doTrash() {
    const paths = [...sel];
    if (paths.length === 0 || busy) return;
    setBusy(true);
    try {
      const r = await invoke<TrashReport>("trash_delete", { paths });
      setRep(r);
      setConfirming(false);
      setSel(new Set());
      setReport(await invoke<DownloadReport>("scan_downloads"));
    } catch (e) {
      setError(errText(e));
      setConfirming(false);
    } finally {
      setBusy(false);
    }
  }

  function closeModal() {
    setConfirming(false);
    setRep(null);
    setSel(new Set());
  }

  function ageText(days: number): string {
    if (days < 1) return "today";
    if (days === 1) return "1 day";
    if (days < 30) return `${days} days`;
    if (days < 365) return `${Math.floor(days / 30)} mo`;
    return `${Math.floor(days / 365)} yr`;
  }

  return (
    <div>
      <div className="topbar">
        <div>
          <h1>Downloads</h1>
          <p>Stale installers and forgotten files in your Downloads folder.</p>
        </div>
        <span className="vtag">v0.9</span>
      </div>
      <div className="card hero">
        <div className="scanrow">
          <button className="btn primary" onClick={() => void runScan()} disabled={busy}>
            {busy && !confirming ? "Scanning…" : "Scan Downloads"}
          </button>
          {report && (
            <>
              <span className="badge">
                {fmtInt(report.entries.length)} files · {fmtBytes(report.totalBytes)}
              </span>
              <span className="badge warn">{oldCount} older than 90 days</span>
              <span className="badge">{fmtBytes(instBytes)} installers</span>
            </>
          )}
        </div>
        <p className="muted small">
          Removals go to the recycle bin first — recover anything from there.
        </p>
        {error !== "" && <div className="err">{error}</div>}
      </div>
      {report && report.entries.length === 0 && (
        <div className="card note">Downloads is empty. 🎉</div>
      )}
      {report && report.entries.length > 0 && (
        <div className="card">
          <h2>Files ({shown.length})</h2>
          <div className="btnrow">
            <button className={filter === "all" ? "btn primary" : "btn"} onClick={() => setFilter("all")}>
              All
            </button>
            <button className={filter === "old" ? "btn primary" : "btn"} onClick={() => setFilter("old")}>
              Older than 90 days
            </button>
            <button className={filter === "large" ? "btn primary" : "btn"} onClick={() => setFilter("large")}>
              Larger than 100 MB
            </button>
            <button className={filter === "installers" ? "btn primary" : "btn"} onClick={() => setFilter("installers")}>
              Installers
            </button>
          </div>
          <table className="dtable">
            <thead>
              <tr>
                <th className="checkcol">
                  <input
                    type="checkbox"
                    className="check"
                    checked={allChecked}
                    onChange={toggleShown}
                    aria-label="Select shown files"
                  />
                </th>
                <th>File</th>
                <th>Size</th>
                <th>Age</th>
                <th>Kind</th>
              </tr>
            </thead>
            <tbody>
              {shown.slice(0, 200).map((e) => (
                <tr key={e.path} className={sel.has(e.path) ? "picked" : ""}>
                  <td>
                    <input
                      type="checkbox"
                      className="check"
                      checked={sel.has(e.path)}
                      onChange={() => toggle(e.path)}
                      aria-label={`Select ${e.name}`}
                    />
                  </td>
                  <td>
                    <span className="fname" title={e.path}>
                      {e.name}
                    </span>
                  </td>
                  <td>
                    <span className="fname">{fmtBytes(e.size)}</span>
                  </td>
                  <td>
                    <span className="muted small">{ageText(e.ageDays)}</span>
                  </td>
                  <td>
                    <span className="muted small">{e.kind}</span>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
          {report.truncated && (
            <p className="muted small">Showing the first 2000 — refine with filters.</p>
          )}
          {!confirming && sel.size > 0 && (
            <div className="btnrow">
              <button
                className="btn danger"
                onClick={() => {
                  setRep(null);
                  setConfirming(true);
                }}
                disabled={busy}
              >
                Trash selected ({sel.size}, {fmtBytes(selBytes)})
              </button>
            </div>
          )}
        </div>
      )}
      {confirming && (
        <ConfirmModal
          paths={[...sel]}
          bytes={selBytes}
          busy={busy}
          report={rep}
          action="trash"
          onConfirm={() => void doTrash()}
          onClose={closeModal}
        />
      )}
    </div>
  );
}

function ContainersScreen() {
  const [report, setReport] = useState<ContainerReport | null>(null);
  const [sel, setSel] = useState<Set<string>>(new Set());
  const [confirming, setConfirming] = useState(false);
  const [rep, setRep] = useState<TrashReport | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  async function runScan() {
    if (busy) return;
    setBusy(true);
    setError("");
    setRep(null);
    setConfirming(false);
    try {
      setReport(await invoke<ContainerReport>("scan_containers"));
      setSel(new Set());
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(false);
    }
  }

  function toggle(id: string) {
    const c = new Set(sel);
    if (c.has(id)) c.delete(id);
    else c.add(id);
    setSel(c);
  }

  const byId = new Map((report?.images ?? []).map((i) => [i.id, i]));

  async function doRemove() {
    const ids = [...sel];
    if (ids.length === 0 || busy) return;
    setBusy(true);
    try {
      const r = await invoke<TrashReport>("remove_images", { ids });
      setRep(r);
      setConfirming(false);
      setSel(new Set());
      setReport(await invoke<ContainerReport>("scan_containers"));
    } catch (e) {
      setError(errText(e));
      setConfirming(false);
    } finally {
      setBusy(false);
    }
  }

  return (
    <div>
      <div className="topbar">
        <div>
          <h1>Containers</h1>
          <p>Unused container images and orphaned build layers.</p>
        </div>
        <span className="vtag">v0.10</span>
      </div>
      <div className="card hero">
        <div className="scanrow">
          <button className="btn primary" onClick={() => void runScan()} disabled={busy}>
            {busy && !confirming ? "Scanning…" : "Scan images"}
          </button>
          {report && report.engine !== "none" && (
            <>
              <span className="badge">via {report.engine}</span>
              <span className="badge warn">{fmtBytes(report.reclaimable)} unused</span>
            </>
          )}
        </div>
        <p className="muted small">
          Only images no container uses can be removed — images in use are
          refused. Removed images can be pulled or rebuilt again.
        </p>
        {error !== "" && <div className="err">{error}</div>}
      </div>
      {report && report.engine === "none" && (
        <div className="card note">{report.note}</div>
      )}
      {report && report.engine !== "none" && report.images.length === 0 && (
        <div className="card note">No images found. 🎉</div>
      )}
      {report && report.images.length > 0 && (
        <div className="card">
          <h2>Images ({report.images.length})</h2>
          <table className="dtable">
            <thead>
              <tr>
                <th className="checkcol" />
                <th>Image</th>
                <th>Size</th>
                <th>Status</th>
              </tr>
            </thead>
            <tbody>
              {report.images.slice(0, 200).map((i) => (
                <tr key={i.id} className={sel.has(i.id) ? "picked" : ""}>
                  <td>
                    <input
                      type="checkbox"
                      className="check"
                      checked={sel.has(i.id)}
                      onChange={() => toggle(i.id)}
                      disabled={i.used}
                      aria-label={`Select ${i.repository}:${i.tag}`}
                    />
                  </td>
                  <td>
                    <span className="fname" title={i.id}>
                      {i.dangling ? "<dangling>" : `${i.repository}:${i.tag}`}
                    </span>
                  </td>
                  <td>
                    <span className="fname">{i.sizeText}</span>
                  </td>
                  <td>
                    {i.used ? (
                      <span className="badge">in use</span>
                    ) : i.dangling ? (
                      <span className="badge warn">dangling</span>
                    ) : (
                      <span className="badge warn">unused</span>
                    )}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
          {!confirming && sel.size > 0 && (
            <div className="btnrow">
              <button
                className="btn danger"
                onClick={() => {
                  setRep(null);
                  setConfirming(true);
                }}
                disabled={busy}
              >
                Remove selected ({sel.size})
              </button>
            </div>
          )}
        </div>
      )}
      {confirming && (
        <div className="card">
          <h2>Remove {sel.size} {sel.size === 1 ? "image" : "images"}?</h2>
          <p className="muted">
            This permanently deletes the images from the engine (there is no
            recycle bin for images). Anything still used by a container is
            refused automatically.
          </p>
          <div className="modallist">
            {[...sel].map((id) => (
              <div key={id} className="modpath" title={id}>
                {(() => {
                  const i = byId.get(id);
                  return i ? `${i.repository}:${i.tag} (${i.sizeText})` : id;
                })()}
              </div>
            ))}
          </div>
          <div className="modalbtns">
            <button className="btn" onClick={() => setConfirming(false)} disabled={busy}>
              Cancel
            </button>
            <button className="btn danger" onClick={() => void doRemove()} disabled={busy}>
              {busy ? "Removing…" : `Remove ${sel.size}`}
            </button>
          </div>
        </div>
      )}
      {rep !== null && (
        <div className="card">
          <h2>{rep.failed === 0 ? "Done" : "Finished with errors"}</h2>
          <div className="modallist">
            {rep.results.map((r) => (
              <div
                key={r.path}
                className={r.ok ? "modok" : "moderr"}
                title={r.ok ? r.path : `${r.path} — ${r.error}`}
              >
                {r.ok ? "✓ " : "✗ "}
                {r.path}
                {r.ok ? "" : ` — ${r.error}`}
              </div>
            ))}
          </div>
          <div className="btnrow">
            <button className="btn" onClick={() => setRep(null)}>
              Dismiss
            </button>
          </div>
        </div>
      )}
    </div>
  );
}

function SimilarScreen() {
  const [dir, setDir] = useState("");
  const [report, setReport] = useState<SimilarReport | null>(null);
  const [sel, setSel] = useState<Set<string>>(new Set());
  const [confirming, setConfirming] = useState(false);
  const [rep, setRep] = useState<TrashReport | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    invoke<string>("default_pictures_dir")
      .then((d) => setDir(d))
      .catch(() => {});
  }, []);

  async function runScan() {
    if (busy || dir.trim() === "") return;
    setBusy(true);
    setError("");
    setRep(null);
    setConfirming(false);
    try {
      setReport(await invoke<SimilarReport>("find_similar_images", { path: dir.trim() }));
      setSel(new Set());
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(false);
    }
  }

  function toggle(path: string) {
    const c = new Set(sel);
    if (c.has(path)) c.delete(path);
    else c.add(path);
    setSel(c);
  }

  function selectRest(group: SimilarGroup) {
    // Keep the largest (first), select everything else.
    const c = new Set(sel);
    for (const f of group.files.slice(1)) c.add(f.path);
    setSel(c);
  }

  const selBytes = (report?.groups ?? [])
    .flatMap((g) => g.files)
    .filter((f) => sel.has(f.path))
    .reduce((a, f) => a + f.size, 0);

  async function doTrash() {
    const paths = [...sel];
    if (paths.length === 0 || busy) return;
    setBusy(true);
    try {
      const r = await invoke<TrashReport>("trash_delete", { paths });
      setRep(r);
      setConfirming(false);
      setSel(new Set());
      setReport(await invoke<SimilarReport>("find_similar_images", { path: dir.trim() }));
    } catch (e) {
      setError(errText(e));
      setConfirming(false);
    } finally {
      setBusy(false);
    }
  }

  function closeModal() {
    setConfirming(false);
    setRep(null);
    setSel(new Set());
  }

  return (
    <div>
      <div className="topbar">
        <div>
          <h1>Similar Images</h1>
          <p>Near-duplicate photos grouped by perceptual hash.</p>
        </div>
        <span className="vtag">v0.10</span>
      </div>
      <div className="card hero">
        <div className="scanrow">
          <input
            className="pathinput"
            value={dir}
            onChange={(e) => setDir(e.target.value)}
            placeholder="Folder to scan"
            aria-label="Folder to scan"
          />
          <button className="btn primary" onClick={() => void runScan()} disabled={busy}>
            {busy && !confirming ? "Scanning…" : "Find similar"}
          </button>
        </div>
        <p className="muted small">
          Images that look the same land in one group — keep the best, trash
          the rest to the recycle bin.
        </p>
        {error !== "" && <div className="err">{error}</div>}
      </div>
      {report && (
        <div className="card">
          <h2>
            Groups ({report.groups.length}) · {fmtInt(report.scanned)} scanned
            {report.errors > 0 ? ` · ${report.errors} unreadable` : ""}
          </h2>
          {report.truncated && (
            <p className="muted small">Capped at 5000 images — scan a smaller folder.</p>
          )}
          {report.groups.length === 0 ? (
            <p className="muted">No similar images found. 🎉</p>
          ) : (
            report.groups.slice(0, 100).map((g, gi) => (
              <div key={g.hash + gi} className="fixgroup">
                <div className="scanrow">
                  <strong>
                    Group {gi + 1} ({g.files.length})
                  </strong>
                  <button className="btn" onClick={() => selectRest(g)}>
                    Select all but largest
                  </button>
                </div>
                <table className="dtable">
                  <tbody>
                    {g.files.map((f, fi) => (
                      <tr key={f.path} className={sel.has(f.path) ? "picked" : ""}>
                        <td className="checkcol">
                          <input
                            type="checkbox"
                            className="check"
                            checked={sel.has(f.path)}
                            onChange={() => toggle(f.path)}
                            aria-label={`Select ${f.path.split(/[/\\]/).pop()}`}
                          />
                        </td>
                        <td>
                          <span className="fname" title={f.path}>
                            {fi === 0 ? "★ " : ""}
                            {f.path.split(/[/\\]/).pop()}
                          </span>
                        </td>
                        <td>
                          <span className="muted small">{fmtBytes(f.size)}</span>
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            ))
          )}
          {!confirming && sel.size > 0 && (
            <div className="btnrow">
              <button
                className="btn danger"
                onClick={() => {
                  setRep(null);
                  setConfirming(true);
                }}
                disabled={busy}
              >
                Trash selected ({sel.size}, {fmtBytes(selBytes)})
              </button>
            </div>
          )}
        </div>
      )}
      {confirming && (
        <ConfirmModal
          paths={[...sel]}
          bytes={selBytes}
          busy={busy}
          report={rep}
          action="trash"
          onConfirm={() => void doTrash()}
          onClose={closeModal}
        />
      )}
    </div>
  );
}

function CloudScreen() {
  const [roots, setRoots] = useState<CloudRoot[] | null>(null);
  const [active, setActive] = useState("");
  const [node, setNode] = useState<ScanNode | null>(null);
  const [dups, setDups] = useState<DupReport | null>(null);
  const [sel, setSel] = useState<Set<string>>(new Set());
  const [confirming, setConfirming] = useState(false);
  const [rep, setRep] = useState<TrashReport | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    invoke<CloudRoot[]>("scan_cloud_roots")
      .then((r) => setRoots(r))
      .catch((e) => setError(errText(e)));
  }, []);

  async function analyze(path: string) {
    if (busy) return;
    setBusy(true);
    setError("");
    setDups(null);
    setSel(new Set());
    setRep(null);
    setConfirming(false);
    try {
      setActive(path);
      setNode(await invoke<ScanNode>("scan_dir", { path }));
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(false);
    }
  }

  async function findDups() {
    if (busy || active === "") return;
    setBusy(true);
    setError("");
    try {
      setDups(await invoke<DupReport>("find_duplicates", { path: active }));
      setSel(new Set());
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(false);
    }
  }

  function toggle(path: string) {
    const c = new Set(sel);
    if (c.has(path)) c.delete(path);
    else c.add(path);
    setSel(c);
  }

  function selectRest(files: string[]) {
    const c = new Set(sel);
    for (const f of files.slice(1)) c.add(f);
    setSel(c);
  }

  const selBytes = (dups?.groups ?? [])
    .flatMap((g) => g.files.map((f) => ({ f, size: g.size })))
    .filter((e) => sel.has(e.f))
    .reduce((a, e) => a + e.size, 0);

  async function doTrash() {
    const paths = [...sel];
    if (paths.length === 0 || busy || active === "") return;
    setBusy(true);
    try {
      const r = await invoke<TrashReport>("trash_delete", { paths });
      setRep(r);
      setConfirming(false);
      setSel(new Set());
      setDups(await invoke<DupReport>("find_duplicates", { path: active }));
    } catch (e) {
      setError(errText(e));
      setConfirming(false);
    } finally {
      setBusy(false);
    }
  }

  function closeModal() {
    setConfirming(false);
    setRep(null);
    setSel(new Set());
  }

  return (
    <div>
      <div className="topbar">
        <div>
          <h1>Cloud Folders</h1>
          <p>What's eating your synced storage, per cloud drive.</p>
        </div>
        <span className="vtag">v0.11</span>
      </div>
      <div className="card hero">
        <p className="muted small">
          Synced folders found on this machine. Analyze one to see its
          largest files, then hunt duplicates — removals go to the recycle
          bin and sync down like any delete.
        </p>
        {error !== "" && <div className="err">{error}</div>}
      </div>
      {roots !== null && roots.length === 0 && (
        <div className="card note">No cloud sync folders found. 🎉</div>
      )}
      {roots !== null && roots.length > 0 && (
        <div className="card">
          <h2>Sync folders ({roots.length})</h2>
          <table className="dtable">
            <tbody>
              {roots.map((r) => (
                <tr key={r.path} className={active === r.path ? "picked" : ""}>
                  <td>
                    <span className="fname" title={r.path}>
                      {r.name}
                    </span>
                    <div className="muted small" title={r.path}>
                      {r.path}
                    </div>
                  </td>
                  <td>
                    <button
                      className="btn"
                      onClick={() => void analyze(r.path)}
                      disabled={busy}
                    >
                      {busy && active === r.path ? "Analyzing…" : "Analyze"}
                    </button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {node && (
        <div className="card">
          <h2>Largest files in {active.split(/[/\\]/).pop()}</h2>
          <div className="scanrow">
            <span className="badge">
              {fmtBytes(node.size)} · {fmtInt(node.files)} files
            </span>
            <button className="btn" onClick={() => void findDups()} disabled={busy}>
              {busy ? "Working…" : "Find duplicates"}
            </button>
          </div>
          <table className="dtable">
            <thead>
              <tr>
                <th>File</th>
                <th>Size</th>
              </tr>
            </thead>
            <tbody>
              {node.largest.slice(0, 10).map((f) => (
                <tr key={f.path}>
                  <td>
                    <span className="fname" title={f.path}>
                      {f.name}
                    </span>
                  </td>
                  <td>
                    <span className="fname">{fmtBytes(f.size)}</span>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {dups && (
        <div className="card">
          <h2>Duplicate groups ({dups.groups.length})</h2>
          {dups.groups.length === 0 ? (
            <p className="muted">No duplicates found. 🎉</p>
          ) : (
            dups.groups.slice(0, 100).map((g, gi) => (
              <div key={g.hash + gi} className="fixgroup">
                <div className="scanrow">
                  <strong>
                    Group {gi + 1} ({g.files.length} × {fmtBytes(g.size)})
                  </strong>
                  <button className="btn" onClick={() => selectRest(g.files)}>
                    Select all but first
                  </button>
                </div>
                <table className="dtable">
                  <tbody>
                    {g.files.map((f) => (
                      <tr key={f} className={sel.has(f) ? "picked" : ""}>
                        <td className="checkcol">
                          <input
                            type="checkbox"
                            className="check"
                            checked={sel.has(f)}
                            onChange={() => toggle(f)}
                            aria-label={`Select ${f.split(/[/\\]/).pop()}`}
                          />
                        </td>
                        <td>
                          <span className="fname" title={f}>
                            {f}
                          </span>
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            ))
          )}
          {!confirming && sel.size > 0 && (
            <div className="btnrow">
              <button
                className="btn danger"
                onClick={() => {
                  setRep(null);
                  setConfirming(true);
                }}
                disabled={busy}
              >
                Trash selected ({sel.size}, {fmtBytes(selBytes)})
              </button>
            </div>
          )}
        </div>
      )}
      {confirming && (
        <ConfirmModal
          paths={[...sel]}
          bytes={selBytes}
          busy={busy}
          report={rep}
          action="trash"
          onConfirm={() => void doTrash()}
          onClose={closeModal}
        />
      )}
    </div>
  );
}

type PrivacyKind = "cache" | "cookies" | "history";

function PrivacyScreen() {
  const [report, setReport] = useState<PrivacyReport | null>(null);
  const [sel, setSel] = useState<Set<string>>(new Set());
  const [confirming, setConfirming] = useState(false);
  const [rep, setRep] = useState<TrashReport | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  function keyOf(browser: string, profile: string, kind: PrivacyKind): string {
    return `${browser}\n${profile}\n${kind}`;
  }

  async function runScan() {
    if (busy) return;
    setBusy(true);
    setError("");
    setRep(null);
    setConfirming(false);
    try {
      setReport(await invoke<PrivacyReport>("scan_privacy"));
      setSel(new Set());
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(false);
    }
  }

  function toggle(browser: string, profile: string, kind: PrivacyKind) {
    const k = keyOf(browser, profile, kind);
    const c = new Set(sel);
    if (c.has(k)) c.delete(k);
    else c.add(k);
    setSel(c);
  }

  const profiles = report?.profiles ?? [];
  const byKey = new Map(
    profiles.flatMap((p) =>
      (["cache", "cookies", "history"] as PrivacyKind[]).map(
        (k) =>
          [
            keyOf(p.browser, p.profile, k),
            {
              label: `${p.browserName} ${p.profile} ${k}`,
              bytes:
                k === "cache" ? p.cacheBytes : k === "cookies" ? p.cookiesBytes : p.historyBytes,
            },
          ] as const
      )
    )
  );
  const selBytes = [...sel].reduce((a, k) => a + (byKey.get(k)?.bytes ?? 0), 0);

  async function doClear() {
    if (sel.size === 0 || busy) return;
    const grouped = new Map<string, PrivacyKind[]>();
    for (const k of sel) {
      const [browser, profile, kind] = k.split("\n");
      const gk = `${browser}\n${profile}`;
      const arr = grouped.get(gk) ?? [];
      arr.push(kind as PrivacyKind);
      grouped.set(gk, arr);
    }
    const items = [...grouped.entries()].map(([gk, kinds]) => {
      const [browser, profile] = gk.split("\n");
      return { browser, profile, kinds };
    });
    setBusy(true);
    try {
      const r = await invoke<TrashReport>("clear_privacy", { items });
      setRep(r);
      setConfirming(false);
      setSel(new Set());
      setReport(await invoke<PrivacyReport>("scan_privacy"));
    } catch (e) {
      setError(errText(e));
      setConfirming(false);
    } finally {
      setBusy(false);
    }
  }

  function kindCell(p: PrivacyProfile, kind: PrivacyKind, bytes: number, label: string) {
    const k = keyOf(p.browser, p.profile, kind);
    const disabled = p.running || bytes === 0;
    return (
      <td>
        <input
          type="checkbox"
          className="check"
          checked={sel.has(k)}
          onChange={() => toggle(p.browser, p.profile, kind)}
          disabled={disabled}
          aria-label={`${label} for ${p.browserName} ${p.profile}`}
        />{" "}
        <span className="muted small">{fmtBytes(bytes)}</span>
      </td>
    );
  }

  return (
    <div>
      <div className="topbar">
        <div>
          <h1>Privacy</h1>
          <p>Browser caches, cookies, and history — closed browsers only.</p>
        </div>
        <span className="vtag">v0.11</span>
      </div>
      <div className="card hero">
        <div className="scanrow">
          <button className="btn primary" onClick={() => void runScan()} disabled={busy}>
            {busy && !confirming ? "Scanning…" : "Scan browsers"}
          </button>
        </div>
        <p className="muted small">
          Clearing cookies signs you out of sites, so pick only what you
          mean. Running browsers are locked — close them first.
        </p>
        {error !== "" && <div className="err">{error}</div>}
      </div>
      {report && (
        <div className="card">
          <h2>Profiles ({report.profiles.length})</h2>
          <p className="muted small">{report.note}</p>
          {report.profiles.length === 0 ? (
            <p className="muted">No browser profiles found.</p>
          ) : (
            <table className="dtable">
              <thead>
                <tr>
                  <th>Profile</th>
                  <th>Cache</th>
                  <th>Cookies</th>
                  <th>History</th>
                  <th>Status</th>
                </tr>
              </thead>
              <tbody>
                {report.profiles.slice(0, 100).map((p) => (
                  <tr key={`${p.browser}:${p.profile}`}>
                    <td>
                      <span className="fname">
                        {p.browserName} · {p.profile}
                      </span>
                    </td>
                    {kindCell(p, "cache", p.cacheBytes, "Cache")}
                    {kindCell(p, "cookies", p.cookiesBytes, "Cookies")}
                    {kindCell(p, "history", p.historyBytes, "History")}
                    <td>
                      {p.running ? (
                        <span className="badge warn">running</span>
                      ) : (
                        <span className="badge">closed</span>
                      )}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
          {!confirming && sel.size > 0 && (
            <div className="btnrow">
              <button
                className="btn danger"
                onClick={() => {
                  setRep(null);
                  setConfirming(true);
                }}
                disabled={busy}
              >
                Clear selected ({sel.size}, {fmtBytes(selBytes)})
              </button>
            </div>
          )}
        </div>
      )}
      {confirming && (
        <div className="card">
          <h2>Clear {sel.size} {sel.size === 1 ? "item" : "items"}?</h2>
          <p className="muted">
            This permanently deletes browser data ({fmtBytes(selBytes)}).
            Cookies will sign you out of sites.
          </p>
          <div className="modallist">
            {[...sel].map((k) => (
              <div key={k} className="modpath">
                {byKey.get(k)?.label ?? k} ({fmtBytes(byKey.get(k)?.bytes ?? 0)})
              </div>
            ))}
          </div>
          <div className="modalbtns">
            <button className="btn" onClick={() => setConfirming(false)} disabled={busy}>
              Cancel
            </button>
            <button className="btn danger" onClick={() => void doClear()} disabled={busy}>
              {busy ? "Clearing…" : `Clear ${sel.size}`}
            </button>
          </div>
        </div>
      )}
      {rep !== null && (
        <div className="card">
          <h2>{rep.failed === 0 ? "Done" : "Finished with errors"}</h2>
          <div className="modallist">
            {rep.results.map((r) => (
              <div
                key={r.path}
                className={r.ok ? "modok" : "moderr"}
                title={r.ok ? r.path : `${r.path} — ${r.error}`}
              >
                {r.ok ? "✓ " : "✗ "}
                {r.path}
                {r.ok ? "" : ` — ${r.error}`}
              </div>
            ))}
          </div>
          <div className="btnrow">
            <button className="btn" onClick={() => setRep(null)}>
              Dismiss
            </button>
          </div>
        </div>
      )}
    </div>
  );
}

function MailScreen() {
  const [report, setReport] = useState<MailReport | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  async function runScan() {
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      setReport(await invoke<MailReport>("scan_mail"));
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(false);
    }
  }

  const total = (report?.attachments ?? []).reduce((a, x) => a + x.size, 0);

  return (
    <div>
      <div className="topbar">
        <div>
          <h1>Mail Attachments</h1>
          <p>Large attachments hiding in local mailboxes.</p>
        </div>
        <span className="vtag">v0.12</span>
      </div>
      <div className="card hero">
        <div className="scanrow">
          <button className="btn primary" onClick={() => void runScan()} disabled={busy}>
            {busy ? "Scanning…" : "Scan mailboxes"}
          </button>
          {report && (
            <>
              <span className="badge">
                {fmtInt(report.attachments.length)} over 1 MB · {fmtBytes(total)}
              </span>
              <span className="badge">{fmtInt(report.scannedMessages)} messages</span>
            </>
          )}
        </div>
        <p className="muted small">
          Read-only: mailboxes are never modified. Delete from your mail app.
        </p>
        {error !== "" && <div className="err">{error}</div>}
      </div>
      {report && (
        <div className="card">
          <h2>Large attachments ({report.attachments.length})</h2>
          <p className="muted small">
            {report.mailboxes.length === 0
              ? "No Thunderbird or Apple Mail stores found."
              : `Stores: ${report.mailboxes.join(", ")}.`}{" "}
            {report.note}
          </p>
          {report.truncated && (
            <p className="muted small">Capped at 500 — biggest first.</p>
          )}
          {report.attachments.length === 0 ? (
            <p className="muted">No large attachments found. 🎉</p>
          ) : (
            <table className="dtable">
              <thead>
                <tr>
                  <th>Size</th>
                  <th>File</th>
                  <th>Subject</th>
                  <th>From</th>
                  <th>Mailbox</th>
                </tr>
              </thead>
              <tbody>
                {report.attachments.slice(0, 200).map((a, i) => (
                  <tr key={`${a.filename}__${i}`}>
                    <td>
                      <span className="fname">{fmtBytes(a.size)}</span>
                    </td>
                    <td>
                      <span className="fname" title={a.filename}>
                        {a.filename}
                      </span>
                    </td>
                    <td>
                      <span className="muted small" title={a.subject}>
                        {a.subject}
                      </span>
                    </td>
                    <td>
                      <span className="muted small" title={a.from}>
                        {a.from}
                      </span>
                    </td>
                    <td>
                      <span className="muted small" title={a.folder}>
                        {a.mailbox}
                      </span>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </div>
      )}
    </div>
  );
}

function About() {
  return (
    <div>
      <div className="topbar">
        <div>
          <h1>About</h1>
          <p>What this app is.</p>
        </div>
      </div>
      <div className="card about">
        <img src="/icon.png" alt="OS Cleaner" className="aboutlogo" />
        <h2>OS Cleaner</h2>
        <p className="muted">by Don Pely · v0.12.0 · MIT License</p>
        <p>
          A cross-platform system cleaner and disk analyzer. v0.12 reports
          large mail attachments without ever touching your mailboxes.
        </p>
        <button
          className="btn"
          onClick={() => openUrl(REPO).catch(() => {})}
        >
          View on GitHub
        </button>
      </div>
    </div>
  );
}
