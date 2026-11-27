import { useEffect, useMemo, useRef, useState, type MouseEvent, type RefObject } from "react";
import { cancelScan, deleteSelected, diskStatus, onDeleteProgress, onProgress, reveal, startScan } from "./api";
import {
  displayPath,
  formatBytes,
  formatDiskBytes,
  formatDuration,
  disposalNote,
  formatSum,
  formatWhen,
  inFinder,
  inTauri,
  isDocker,
  kindLabel,
  removalPhrase,
  shorten,
  sumBytes,
} from "./format";
import { Logo, MenuIcon } from "./icons";
import { ResultTable } from "./table";
import {
  FILTERS,
  type DiskStatus,
  type FilterId,
  type Item,
  type ItemKind,
  type DeleteProgress,
  type Progress,
  type ScanReport,
} from "./types";

const SMALL = 1024 * 1024;
const DELETE_LIMIT = 2000;
const PAGE_SIZE = 50;

const SAFETY_FILTERS = [
  { id: "any", label: "Any label" },
  { id: "safe", label: "Safe to delete" },
  { id: "review", label: "Check first" },
  { id: "locked", label: "Locked" },
  { id: "in_use", label: "Cannot remove" },
] as const;

const KIND_FILTERS: { id: "any" | ItemKind; label: string }[] = [
  { id: "any", label: "Any kind" },
  { id: "directory", label: "Folder" },
  { id: "file", label: "File" },
  { id: "docker_image", label: "Image" },
  { id: "docker_container", label: "Container" },
  { id: "docker_volume", label: "Volume" },
  { id: "docker_build_cache", label: "Build cache" },
  { id: "disk_snapshot", label: "Snapshot" },
];

export function App() {
  const [report, setReport] = useState<ScanReport | null>(null);
  const [progress, setProgress] = useState<Progress | null>(null);
  const [deleteProgress, setDeleteProgress] = useState<DeleteProgress | null>(null);
  const [scanning, setScanning] = useState(false);
  const [stopping, setStopping] = useState(false);
  const [busy, setBusy] = useState(false);
  const [filter, setFilter] = useState<FilterId>("all");
  const [query, setQuery] = useState("");
  const [hideSmall, setHideSmall] = useState(true);
  const [safety, setSafety] = useState<(typeof SAFETY_FILTERS)[number]["id"]>("any");
  const [kind, setKind] = useState<(typeof KIND_FILTERS)[number]["id"]>("any");
  const [page, setPage] = useState(1);
  const [sortKey, setSortKey] = useState<"size" | "path">("size");
  const [sortDir, setSortDir] = useState<"asc" | "desc">("desc");
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [anchor, setAnchor] = useState<number | null>(null);
  const [activeId, setActiveId] = useState<string | null>(null);
  const [confirming, setConfirming] = useState(false);
  const [menu, setMenu] = useState<{ x: number; y: number; id: string } | null>(null);
  const [disk, setDisk] = useState<DiskStatus | null>(null);
  const [diskError, setDiskError] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [hiddenWarnings, setHiddenWarnings] = useState<Set<string>>(new Set());
  const [copied, setCopied] = useState(false);
  const copyTimer = useRef<number | undefined>(undefined);
  const menuRef = useRef<HTMLDivElement | null>(null);
  const diskBusy = useRef(false);
  const pullDisk = useRef<(quiet: boolean) => void>(() => {});
  pullDisk.current = (quiet) => {
    if (!inTauri() || diskBusy.current) return;
    diskBusy.current = true;
    diskStatus()
      .then((next) => {
        setDisk(next);
        setDiskError(null);
      })
      .catch((cause: unknown) => {
        if (!quiet) setDiskError(cause instanceof Error ? cause.message : String(cause));
      })
      .finally(() => {
        diskBusy.current = false;
      });
  };

  useEffect(() => {
    if (!inTauri()) return;
    let alive = true;
    let unlistenScan: (() => void) | undefined;
    let unlistenDelete: (() => void) | undefined;
    onProgress((next) => {
      if (alive) setProgress(next);
    }).then((fn) => {
      if (!alive) fn();
      else unlistenScan = fn;
    });
    onDeleteProgress((next) => {
      if (!alive) return;
      setDeleteProgress(next);
      if (next.ids.length === 0) return;
      const gone = new Set(next.ids);
      setReport((current) =>
        current
          ? { ...current, items: current.items.filter((item) => !gone.has(item.id)) }
          : current,
      );
      setSelected((current) => {
        let changed = false;
        const kept = new Set(current);
        for (const id of gone) {
          if (kept.delete(id)) changed = true;
        }
        return changed ? kept : current;
      });
      pullDisk.current(true);
    }).then((fn) => {
      if (!alive) fn();
      else unlistenDelete = fn;
    });
    return () => {
      alive = false;
      unlistenScan?.();
      unlistenDelete?.();
    };
  }, []);

  useEffect(() => () => window.clearTimeout(copyTimer.current), []);

  useEffect(() => {
    if (!inTauri()) return;
    let alive = true;
    diskStatus()
      .then((next) => {
        if (alive) {
          setDisk(next);
          setDiskError(null);
        }
      })
      .catch((cause: unknown) => {
        if (alive) setDiskError(cause instanceof Error ? cause.message : String(cause));
      });
    return () => {
      alive = false;
    };
  }, []);

  useEffect(() => {
    if (!inTauri() || (!scanning && !busy)) return;
    let alive = true;
    pullDisk.current(true);
    const timer = window.setInterval(() => {
      if (alive) pullDisk.current(true);
    }, 400);
    return () => {
      alive = false;
      window.clearInterval(timer);
    };
  }, [scanning, busy]);

  useEffect(() => {
    setPage(1);
  }, [filter, query, safety, kind, hideSmall, sortKey, sortDir]);

  useEffect(() => {
    if (!menu) return;
    const onPointer = (event: globalThis.MouseEvent) => {
      const target = event.target;
      if (target instanceof Node && menuRef.current?.contains(target)) return;
      setMenu(null);
    };
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") setMenu(null);
    };
    const close = () => setMenu(null);
    window.addEventListener("mousedown", onPointer);
    window.addEventListener("keydown", onKey);
    window.addEventListener("scroll", close, true);
    window.addEventListener("resize", close);
    return () => {
      window.removeEventListener("mousedown", onPointer);
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("scroll", close, true);
      window.removeEventListener("resize", close);
    };
  }, [menu]);

  useEffect(() => {
    if (!confirming) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") setConfirming(false);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [confirming]);

  const home = report?.home ?? "";

  const { visible, hiddenSmall, hiddenBytes } = useMemo(() => {
    const items = report?.items ?? [];
    const q = query.trim().toLowerCase();
    let hiddenSmall = 0;
    let hiddenBytes = 0;
    const visible = items.filter((item) => {
      if (!matchesFilter(item, filter)) return false;
      if (q && !`${item.title} ${item.path} ${item.reason} ${item.detail}`.toLowerCase().includes(q)) return false;
      if (safety !== "any" && safetyKey(item) !== safety) return false;
      if (kind !== "any" && item.kind !== kind) return false;
      if (hideSmall && !item.protected && item.bytes != null && item.bytes < SMALL) {
        hiddenSmall += 1;
        hiddenBytes += item.bytes;
        return false;
      }
      return true;
    });
    visible.sort((a, b) => compareItems(a, b, sortKey, sortDir));
    return { visible, hiddenSmall, hiddenBytes };
  }, [report, filter, query, safety, kind, hideSmall, sortKey, sortDir]);

  const categoryStats = useMemo(() => {
    const items = report?.items ?? [];
    return FILTERS.map((entry) => {
      const rows = items.filter((item) => {
        if (!matchesFilter(item, entry.id)) return false;
        if (hideSmall && !item.protected && item.bytes != null && item.bytes < SMALL) return false;
        return true;
      });
      return { id: entry.id, count: rows.length, bytes: sumBytes(rows).known };
    });
  }, [report, hideSmall]);

  const pageCount = Math.max(1, Math.ceil(visible.length / PAGE_SIZE));
  const safePage = Math.min(page, pageCount);
  const pageItems = visible.slice((safePage - 1) * PAGE_SIZE, safePage * PAGE_SIZE);
  const pageRemovable = pageItems.filter((item) => item.deletable);
  const pageAllSelected = pageRemovable.length > 0 && pageRemovable.every((item) => selected.has(item.id));
  const pageSomeSelected = pageRemovable.some((item) => selected.has(item.id));

  const selectedItems = useMemo(
    () => (report?.items ?? []).filter((item) => selected.has(item.id) && item.deletable),
    [report, selected],
  );
  const active =
    (report?.items ?? []).find((item) => item.id === activeId) ?? selectedItems[0] ?? null;
  const menuItem = menu
    ? (report?.items ?? []).find((item) => item.id === menu.id) ?? null
    : null;

  async function requestStop() {
    setStopping(true);
    try {
      await cancelScan();
    } catch (cause) {
      setStopping(false);
      setError(cause instanceof Error ? cause.message : String(cause));
    }
  }

  async function onScan() {
    if (scanning || busy) {
      await requestStop();
      return;
    }
    setStopping(false);
    setScanning(true);
    setError(null);
    setNote(null);
    setHiddenWarnings(new Set());
    setProgress({ phase: "Starting", path: "", found: 0, sized: 0, sizeTotal: 0 });
    try {
      const next = await startScan();
      setReport(next);
      setSelected(new Set());
      setAnchor(null);
      setActiveId(null);
      setConfirming(false);
      if (next.cancelled) setNote("Scan stopped. You can review what was found so far.");
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setScanning(false);
      setStopping(false);
      setProgress(null);
      void refreshDisk();
    }
  }

  function toggle(id: string) {
    setSelected((current) => {
      const next = new Set(current);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  }

  function onRowClick(event: MouseEvent, index: number, item: Item) {
    setActiveId(item.id);
    if (!item.deletable) return;
    if (event.shiftKey && anchor != null) {
      const [start, end] = [Math.min(anchor, index), Math.max(anchor, index)];
      setSelected((current) => {
        const next = new Set(current);
        for (let cursor = start; cursor <= end; cursor += 1) {
          const row = pageItems[cursor];
          if (row?.deletable) next.add(row.id);
        }
        return next;
      });
      return;
    }
    if (event.metaKey || event.ctrlKey) {
      toggle(item.id);
      setAnchor(index);
      return;
    }
    setSelected(new Set([item.id]));
    setAnchor(index);
  }

  function onRowContext(event: MouseEvent, index: number, item: Item) {
    event.preventDefault();
    if (event.ctrlKey && event.button !== 2) return;
    setActiveId(item.id);
    setAnchor(index);
    if (!selected.has(item.id)) {
      setSelected(item.deletable ? new Set([item.id]) : new Set());
    }
    const width = 220;
    const height = 88;
    setMenu({
      id: item.id,
      x: Math.max(8, Math.min(event.clientX, window.innerWidth - width)),
      y: Math.max(8, Math.min(event.clientY, window.innerHeight - height)),
    });
  }

  function selectSafe() {
    choose(
      visible.filter((item) => item.deletable && !item.caution).map((item) => item.id),
      "safe",
    );
  }

  function selectMatches() {
    choose(
      visible.filter((item) => item.deletable).map((item) => item.id),
      "matching",
    );
  }

  function choose(ids: string[], label: string) {
    if (ids.length <= DELETE_LIMIT) {
      setSelected(new Set(ids));
      return;
    }
    const bytes = new Map(visible.map((item) => [item.id, item.bytes ?? 0]));
    const largest = [...ids].sort(
      (left, right) => (bytes.get(right) ?? 0) - (bytes.get(left) ?? 0),
    );
    setSelected(new Set(largest.slice(0, DELETE_LIMIT)));
    setNote(
      `${ids.length} ${label} rows. The ${DELETE_LIMIT} largest are selected. Narrow the filters, remove those, then scan again for the rest.`,
    );
  }

  function togglePage(select: boolean) {
    setSelected((current) => {
      const next = new Set(current);
      for (const row of pageItems) {
        if (!row.deletable) continue;
        if (select) next.add(row.id);
        else next.delete(row.id);
      }
      return next;
    });
  }

  async function confirmRemove() {
    if (!report || selectedItems.length === 0) return;
    setBusy(true);
    setError(null);
    setDeleteProgress({
      removed: 0,
      failed: 0,
      total: selectedItems.length,
      files: 0,
      percent: 0,
      title: selectedItems[0]?.title ?? "",
      ids: [],
    });
    try {
      const outcome = await deleteSelected(
        report.scanId,
        selectedItems.map((item) => item.id),
      );
      const removed = new Set(outcome.removedIds);
      setReport((current) =>
        current
          ? { ...current, items: current.items.filter((item) => !removed.has(item.id)) }
          : current,
      );
      setSelected((current) => {
        const next = new Set(current);
        for (const id of outcome.removedIds) next.delete(id);
        return next;
      });
      setConfirming(false);
      if (outcome.cancelled) {
        const real = outcome.failed.filter(
          (failure) => failure.message !== "Stopped before this finished.",
        );
        setNote(
          `Removal stopped. ${outcome.removedIds.length} removed. The rest stay in the list.`,
        );
        if (real.length > 0) setError(failureText(real));
      } else if (outcome.failed.length === 0) {
        setNote(`${outcome.removedIds.length} removed. ${disposalNote(selectedItems)}`);
      } else {
        setError(
          `${outcome.removedIds.length} removed. ${failureText(outcome.failed)}`,
        );
      }
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setBusy(false);
      setStopping(false);
      setDeleteProgress(null);
      void refreshDisk();
    }
  }

  async function refreshDisk() {
    if (!inTauri()) return;
    try {
      setDisk(await diskStatus());
      setDiskError(null);
    } catch (cause) {
      setDiskError(cause instanceof Error ? cause.message : String(cause));
    }
  }

  async function onReveal(item: Item) {
    setError(null);
    try {
      await reveal(item.id);
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    }
  }

  async function onCopy(path: string) {
    await navigator.clipboard.writeText(path);
    setCopied(true);
    window.clearTimeout(copyTimer.current);
    copyTimer.current = window.setTimeout(() => setCopied(false), 1200);
  }

  if (!inTauri()) {
    return (
      <main className="boot">
        <h1>MacSpaceFix</h1>
        <p>Open this app with <code>npm run tauri dev</code> from the macspacefix folder. The scanner runs in the desktop shell, not in a browser tab.</p>
      </main>
    );
  }

  const removable = (report?.items ?? []).filter((item) => item.deletable);
  const locked = (report?.items ?? []).filter((item) => item.protected);
  const reclaim = sumBytes(removable);

  return (
    <div className="shell">
      <aside className="sidebar">
        <div className="brand">
          <Logo />
          <div>
            <strong>MacSpaceFix</strong>
            <em>Reclaim Your Mac's Space.</em>
          </div>
        </div>
        <div className="disk" aria-label="Startup disk">
          {disk ? (
            <>
              <div className="disk-head">
                <strong>{disk.name}</strong>
                <span>{diskPercent(disk)}% full</span>
              </div>
              <div
                className={`disk-bar ${diskTone(disk)}`}
                role="meter"
                aria-valuemin={0}
                aria-valuemax={100}
                aria-valuenow={diskPercent(disk)}
                aria-label={`${disk.name} is ${diskPercent(disk)} percent full`}
              >
                <span style={{ width: `${diskPercent(disk)}%` }} />
              </div>
              <p>
                {formatDiskBytes(disk.usedBytes)} used
                <br />
                {formatDiskBytes(disk.freeBytes)} free of {formatDiskBytes(disk.totalBytes)}
              </p>
              <p className="disk-note">
                Updates while a scan or removal is running. Trash still uses space until you empty
                it.
              </p>
            </>
          ) : (
            <p>{diskError ?? "Reading the startup disk…"}</p>
          )}
        </div>
        <nav>
          {FILTERS.map((entry) => {
            const stats = categoryStats.find((row) => row.id === entry.id);
            return (
              <button
                key={entry.id}
                className={filter === entry.id ? "nav active" : "nav"}
                onClick={() => setFilter(entry.id)}
                type="button"
              >
                <span className="nav-label">
                  <MenuIcon id={entry.id} />
                  {entry.label}
                </span>
                <span className="nav-meta">
                  {report ? formatBytes(stats?.count ? stats.bytes : 0) : "—"}
                  <small>{report ? stats?.count ?? 0 : ""}</small>
                </span>
              </button>
            );
          })}
        </nav>
        <p className="side-note">
          These names filter the list. A scan also checks home caches, Cursor data, Android emulator images, temporary files, Trash, local snapshots, and Docker, plus project folders when they exist: ~/Developer, ~/projects, ~/code, ~/src, ~/dev, and ~/go/src. Desktop, Documents, Downloads, Pictures, and Music are searched for build output. Loose files there, plus Mail, Messages, and photo or music libraries, are listed to review.
        </p>
        <p className="side-note">
          To lock a folder or a Docker name, add it to
          <span className="side-path">
            ~/Library/Application Support/
            <br />
            MacSpaceFix/exclusions.json
          </span>
          then scan again. <code>lock</code> is a folder. <code>names</code> is a name. <code>roots</code> is an extra project folder to search.
        </p>
      </aside>

      <section className="main">
        <header className="top">
          <div className="top-copy">
            <h1>Find space. Clean safely.</h1>
            <p>
              {report
                ? `${removable.length} removable · ${formatBytes(reclaim.known)} · ${locked.length} locked${
                    report.cancelled ? " · scan stopped" : ""
                  } · ${formatDuration(report.durationMs)}`
                : "Scan build output, caches, Cursor data, Android emulator images, temporary files, Trash, mounted volumes, and local snapshots. Then choose what to remove."}
            </p>
          </div>
          <div className="top-actions">
            <button className="btn primary" type="button" onClick={onScan}>
              {scanning || busy ? <span className="spinner" /> : null}
              {stopping ? "Stopping…" : scanning || busy ? "Stop" : report ? "Scan again" : "Scan Mac"}
            </button>
            <button className="btn" type="button" onClick={selectSafe} disabled={!report || scanning || busy}>
              Select safe to delete
            </button>
            <button className="btn" type="button" onClick={selectMatches} disabled={!report || scanning || busy}>
              Select matches
            </button>
            <button className="btn" type="button" onClick={() => setSelected(new Set())} disabled={selected.size === 0 || busy}>
              Clear
            </button>
            <button
              className="btn danger"
              type="button"
              disabled={selectedItems.length === 0 || selectedItems.length > DELETE_LIMIT || scanning || busy}
              onClick={() => setConfirming(true)}
            >
              {selectedItems.length === 0
                ? "Remove"
                : `${removalPhrase(selectedItems)} · ${selectedItems.length}`}
            </button>
          </div>
        </header>

        {scanning && progress && (
          <div className="progress">
            <div className="progress-line" />
            <p>
              <strong>{progress.phase}</strong>
              {progress.sizeTotal > 0
                ? ` · measuring ${progress.sized} of ${progress.sizeTotal}`
                : progress.found > 0
                  ? ` · ${progress.found} found`
                  : ""}
              {progress.path ? <span>{shorten(displayPath(progress.path, home), 96)}</span> : null}
            </p>
          </div>
        )}

        <Messages
          error={error}
          note={note}
          warnings={(report?.warnings ?? []).filter((warning) => !hiddenWarnings.has(warning))}
          onDismissError={() => setError(null)}
          onDismissNote={() => setNote(null)}
          onDismissWarning={(warning) =>
            setHiddenWarnings((current) => new Set(current).add(warning))
          }
          onDismissAll={() => {
            setError(null);
            setNote(null);
            setHiddenWarnings(new Set(report?.warnings ?? []));
          }}
        />

        <div className="toolbar">
          <input
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            placeholder="Search name, path, or reason"
            aria-label="Search results"
          />
          <select aria-label="Safety filter" value={safety} onChange={(event) => setSafety(event.target.value as typeof safety)}>
            {SAFETY_FILTERS.map((entry) => (
              <option key={entry.id} value={entry.id}>
                {entry.label}
              </option>
            ))}
          </select>
          <select aria-label="Kind filter" value={kind} onChange={(event) => setKind(event.target.value as typeof kind)}>
            {KIND_FILTERS.map((entry) => (
              <option key={entry.id} value={entry.id}>
                {entry.label}
              </option>
            ))}
          </select>
          <label className="chip check">
            <input
              type="checkbox"
              checked={hideSmall}
              onChange={(event) => setHideSmall(event.target.checked)}
            />
            Hide under 1 MB
          </label>
          {report && (
            <span className="muted">{formatBytes(sumBytes(visible).known)} in this list</span>
          )}
          {hiddenSmall > 0 && (
            <span className="muted">
              {hiddenSmall} small · {formatBytes(hiddenBytes)} hidden
            </span>
          )}
          {selectedItems.length > DELETE_LIMIT && (
            <span className="muted">Select at most {DELETE_LIMIT} rows at a time.</span>
          )}
        </div>

        <div className="body">
          <ResultTable
            items={pageItems}
            total={visible.length}
            page={safePage}
            pageCount={pageCount}
            pageSize={PAGE_SIZE}
            home={home}
            selected={selected}
            activeId={active?.id ?? null}
            scanned={report != null}
            scanning={scanning}
            sortKey={sortKey}
            sortDir={sortDir}
            onSort={(key) => {
              if (sortKey === key) setSortDir((dir) => (dir === "desc" ? "asc" : "desc"));
              else {
                setSortKey(key);
                setSortDir(key === "size" ? "desc" : "asc");
              }
            }}
            pageAllSelected={pageAllSelected}
            pageSomeSelected={pageSomeSelected}
            onPage={setPage}
            onRowClick={onRowClick}
            onRowContext={onRowContext}
            onToggle={(item, index) => {
              if (!item.deletable) return;
              toggle(item.id);
              setAnchor(index);
              setActiveId(item.id);
            }}
            onTogglePage={togglePage}
          />
          <Inspector
            item={active}
            home={home}
            count={selectedItems.length}
            total={formatSum(selectedItems)}
            copied={copied}
            onCopy={onCopy}
            onReveal={onReveal}
          />
        </div>
      </section>

      {menu && (
        <RowMenu
          menuRef={menuRef}
          x={menu.x}
          y={menu.y}
          removeLabel={
            selectedItems.length > 1
              ? `${removalPhrase(selectedItems)} · ${selectedItems.length}`
              : selectedItems.length === 1
                ? removalPhrase(selectedItems)
                : "Remove"
          }
          canRemove={selectedItems.length > 0 && selectedItems.length <= DELETE_LIMIT && !scanning && !busy}
          canReveal={Boolean(menuItem && inFinder(menuItem))}
          onRemove={() => {
            setMenu(null);
            setConfirming(true);
          }}
          onReveal={() => {
            const item = menuItem;
            setMenu(null);
            if (item) void onReveal(item);
          }}
        />
      )}

      {confirming && (
        <div className="modal-back" onClick={() => !busy && setConfirming(false)}>
          <div
            className="modal"
            role="dialog"
            aria-modal="true"
            aria-labelledby="confirm-title"
            onClick={(event) => event.stopPropagation()}
          >
            <h2 id="confirm-title">{removalPhrase(selectedItems)}</h2>
            <p className="modal-lead">
              {selectedItems.length} selected · {formatSum(selectedItems)}.{" "}
              {selectedItems.filter((item) => item.caution).length} need a closer look. Locked rows are not included.
            </p>
            {busy && deleteProgress && (
              <div className="delete-progress" aria-live="polite">
                <p>
                  <strong>
                    {deleteProgress.removed} of {deleteProgress.total} deleted · {deleteProgress.percent}%
                  </strong>
                  {deleteProgress.failed > 0 ? <span>{deleteProgress.failed} failed</span> : null}
                </p>
                {deleteProgress.files > 0 && (
                  <p>
                    {deleteProgress.files.toLocaleString()}{" "}
                    {deleteProgress.files === 1 ? "file" : "files"} deleted
                  </p>
                )}
                {deleteProgress.title && <p className="delete-current">{deleteProgress.title}</p>}
                <div
                  className="delete-meter"
                  role="progressbar"
                  aria-valuemin={0}
                  aria-valuemax={100}
                  aria-valuenow={deleteProgress.percent}
                  aria-label="Removal progress"
                >
                  <span style={{ width: `${deleteProgress.percent}%` }} />
                </div>
              </div>
            )}
            <ul className="modal-list">
              {selectedItems.map((item) => (
                <li key={item.id}>
                  <span className={`badge ${item.caution ? "review" : "safe"}`}>{item.safety}</span>
                  <span title={displayPath(item.path, home)}>{item.title}</span>
                  <em>{formatBytes(item.bytes)}</em>
                </li>
              ))}
            </ul>
            <p className="modal-foot">{disposalNote(selectedItems)}</p>
            <div className="modal-actions">
              <button
                className="btn"
                type="button"
                onClick={() => {
                  if (busy) {
                    void requestStop();
                    return;
                  }
                  setConfirming(false);
                }}
              >
                {stopping ? "Stopping…" : busy ? "Stop" : "Cancel"}
              </button>
              <button className="btn danger" type="button" onClick={confirmRemove} disabled={busy}>
                {busy ? `Removing… ${deleteProgress?.percent ?? 0}%` : removalPhrase(selectedItems)}
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}


function RowMenu({
  menuRef,
  x,
  y,
  removeLabel,
  canRemove,
  canReveal,
  onRemove,
  onReveal,
}: {
  menuRef: RefObject<HTMLDivElement | null>;
  x: number;
  y: number;
  removeLabel: string;
  canRemove: boolean;
  canReveal: boolean;
  onRemove: () => void;
  onReveal: () => void;
}) {
  return (
    <div
      ref={menuRef}
      className="row-menu"
      role="menu"
      style={{ left: x, top: y }}
    >
      <button
        className="danger-item"
        type="button"
        role="menuitem"
        disabled={!canRemove}
        title={canRemove ? "Remove the selected rows" : "Select a removable row first"}
        onClick={onRemove}
      >
        {removeLabel}
      </button>
      <button
        type="button"
        role="menuitem"
        disabled={!canReveal}
        title={canReveal ? "Show this row in Finder" : "This row is not a file in Finder"}
        onClick={onReveal}
      >
        Show in Finder
      </button>
    </div>
  );
}

function Inspector({
  item,
  home,
  count,
  total,
  copied,
  onCopy,
  onReveal,
}: {
  item: Item | null;
  home: string;
  count: number;
  total: string;
  copied: boolean;
  onCopy: (path: string) => void;
  onReveal: (item: Item) => void;
}) {
  if (!item) {
    return (
      <aside className="inspector">
        <h2>Selection</h2>
        <p>
          {count === 0
            ? "Select a row to see its path and why it was listed. Command-click or Control-click adds rows. Right-click to remove them or show a file in Finder."
            : `${count} selected · ${total}`}
        </p>
      </aside>
    );
  }
  const shown = displayPath(item.path, home);
  return (
    <aside className="inspector">
      <h2>{count > 1 ? `${count} selected` : item.title}</h2>
      {count > 1 && <p className="total">{total}</p>}
      <dl>
        <div>
          <dt>Safety</dt>
          <dd>{item.safety}</dd>
        </div>
        <div>
          <dt>Kind</dt>
          <dd>{kindLabel(item)}</dd>
        </div>
        <div>
          <dt>Size</dt>
          <dd>{formatBytes(item.bytes)}</dd>
        </div>
        {item.modifiedMs != null && (
          <div>
            <dt>Modified</dt>
            <dd>{formatWhen(item.modifiedMs)}</dd>
          </div>
        )}
      </dl>
      <p className="reason">{item.reason}</p>
      {item.detail && <p className="detail">{item.detail}</p>}
      {item.protected && (
        <p className="lock-note">This stays on disk because it is on your exclusion list.</p>
      )}
      <p className="fullpath">{shown}</p>
      <div className="inspector-actions">
        <button className="btn" type="button" onClick={() => onCopy(item.path)}>
          {copied ? "Copied" : "Copy path"}
        </button>
        {inFinder(item) && (
          <button className="btn" type="button" onClick={() => onReveal(item)}>
            Show in Finder
          </button>
        )}
      </div>
    </aside>
  );
}

function safetyKey(item: Item): "safe" | "review" | "locked" | "in_use" {
  if (item.protected) return "locked";
  if (!item.deletable) return "in_use";
  if (item.caution) return "review";
  return "safe";
}

function matchesFilter(item: Item, filter: FilterId): boolean {
  if (filter === "all") return true;
  if (filter === "protected") return item.protected;
  if (item.category === filter) return true;
  return filter === "docker" && item.protected && isDocker(item);
}

function compareItems(a: Item, b: Item, sortKey: "size" | "path", sortDir: "asc" | "desc"): number {
  if (sortKey === "size") {
    if (a.bytes == null && b.bytes == null) return a.path.localeCompare(b.path);
    if (a.bytes == null) return 1;
    if (b.bytes == null) return -1;
    if (a.bytes !== b.bytes) {
      return sortDir === "desc" ? (a.bytes < b.bytes ? 1 : -1) : a.bytes < b.bytes ? -1 : 1;
    }
  } else {
    const path = a.path.localeCompare(b.path);
    if (path !== 0) return sortDir === "desc" ? -path : path;
  }
  return a.title.localeCompare(b.title);
}

function failureText(failed: { title: string; message: string }[]): string {
  const shown = failed.slice(0, 5).map((failure) => failure.message);
  const extra = failed.length > shown.length ? `\n${failed.length - shown.length} more were left in place.` : "";
  if (failed.length === 1) return shown[0] ?? "";
  return `${failed.length} could not be removed.\n${shown.join("\n")}${extra}`;
}

function diskPercent(disk: DiskStatus): number {
  if (disk.totalBytes <= 0) return 0;
  return Math.min(100, Math.round((disk.usedBytes / disk.totalBytes) * 100));
}

function diskTone(disk: DiskStatus): string {
  const percent = diskPercent(disk);
  if (percent >= 90) return "full";
  if (percent >= 75) return "warn";
  return "";
}

function Messages({
  error,
  note,
  warnings,
  onDismissError,
  onDismissNote,
  onDismissWarning,
  onDismissAll,
}: {
  error: string | null;
  note: string | null;
  warnings: string[];
  onDismissError: () => void;
  onDismissNote: () => void;
  onDismissWarning: (warning: string) => void;
  onDismissAll: () => void;
}) {
  const count = (error ? 1 : 0) + (note ? 1 : 0) + warnings.length;
  if (count === 0) return null;
  return (
    <div className="banners">
      {count > 1 && (
        <button className="dismiss-all" type="button" onClick={onDismissAll}>
          Dismiss all
        </button>
      )}
      {error && (
        <Banner tone="bad" onClose={onDismissError}>
          {error}
        </Banner>
      )}
      {note && (
        <Banner tone="ok" onClose={onDismissNote}>
          {note}
        </Banner>
      )}
      {warnings.map((warning) => (
        <Banner key={warning} tone="warn" onClose={() => onDismissWarning(warning)}>
          {warning}
        </Banner>
      ))}
    </div>
  );
}

function Banner({
  tone,
  children,
  onClose,
}: {
  tone: "bad" | "ok" | "warn";
  children: string;
  onClose: () => void;
}) {
  return (
    <div className={`banner ${tone}`} role="status">
      <p>{children}</p>
      <button className="banner-x" type="button" aria-label="Dismiss" onClick={onClose}>
        ×
      </button>
    </div>
  );
}

