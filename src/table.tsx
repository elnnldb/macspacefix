import { useState, type MouseEvent, type PointerEvent } from "react";
import { displayPath, formatBytes } from "./format";
import type { Item } from "./types";

type ColumnKey = "name" | "path" | "reason" | "size";

const COLUMN_WIDTH: Record<ColumnKey, number> = {
  name: 180,
  path: 280,
  reason: 240,
  size: 96,
};

const COLUMN_MIN: Record<ColumnKey, number> = {
  name: 96,
  path: 120,
  reason: 120,
  size: 72,
};

export function ResultTable({
  items,
  total,
  page,
  pageCount,
  pageSize,
  home,
  selected,
  activeId,
  scanned,
  scanning,
  pageAllSelected,
  pageSomeSelected,
  onPage,
  onRowClick,
  onRowContext,
  sortKey,
  sortDir,
  onSort,
  onToggle,
  onTogglePage,
}: {
  items: Item[];
  total: number;
  page: number;
  pageCount: number;
  pageSize: number;
  home: string;
  selected: Set<string>;
  activeId: string | null;
  scanned: boolean;
  scanning: boolean;
  pageAllSelected: boolean;
  pageSomeSelected: boolean;
  onPage: (page: number) => void;
  onRowClick: (event: MouseEvent, index: number, item: Item) => void;
  onRowContext: (event: MouseEvent, index: number, item: Item) => void;
  sortKey: "size" | "path";
  sortDir: "asc" | "desc";
  onSort: (key: "size" | "path") => void;
  onToggle: (item: Item, index: number) => void;
  onTogglePage: (select: boolean) => void;
}) {
  const [widths, setWidths] = useState(COLUMN_WIDTH);

  function resizeColumn(key: ColumnKey, event: PointerEvent<HTMLSpanElement>) {
    event.preventDefault();
    event.stopPropagation();
    const handle = event.currentTarget;
    const startX = event.clientX;
    const startWidth = widths[key];
    handle.setPointerCapture(event.pointerId);
    const move = (next: globalThis.PointerEvent) => {
      const width = Math.max(COLUMN_MIN[key], startWidth + next.clientX - startX);
      setWidths((current) => ({ ...current, [key]: width }));
    };
    const stop = (next: globalThis.PointerEvent) => {
      handle.releasePointerCapture(next.pointerId);
      handle.removeEventListener("pointermove", move);
      handle.removeEventListener("pointerup", stop);
      handle.removeEventListener("pointercancel", stop);
    };
    handle.addEventListener("pointermove", move);
    handle.addEventListener("pointerup", stop);
    handle.addEventListener("pointercancel", stop);
  }

  if (!scanned && !scanning) {
    return (
      <div className="empty">
        <h2>Nothing is deleted during a scan</h2>
        <ol>
          <li>Scan projects, caches, temp files, and Docker.</li>
          <li>Safe to delete can be created again. Check first means look before you remove it. Cannot remove means Docker is still using it.</li>
          <li>Click a row to select it. Command-click or Control-click adds more. Shift-click selects a range.</li>
          <li>Right-click for Remove or Show in Finder.</li>
        </ol>
      </div>
    );
  }

  const from = total === 0 ? 0 : (page - 1) * pageSize + 1;
  const to = Math.min(total, page * pageSize);

  const tableWidth = 44 + 132 + widths.name + widths.path + widths.reason + widths.size;

  return (
    <div className="table-panel">
      <div className="table-scroll">
        <table className="results" style={{ minWidth: tableWidth }}>
          <colgroup>
            <col style={{ width: 44 }} />
            <col style={{ width: 132 }} />
            <col style={{ width: widths.name }} />
            <col style={{ width: widths.path }} />
            <col style={{ width: widths.reason }} />
            <col style={{ width: widths.size }} />
          </colgroup>
          <thead>
            <tr>
              <th className="col-check">
                <input
                  type="checkbox"
                  checked={pageAllSelected}
                  ref={(node) => {
                    if (node) node.indeterminate = pageSomeSelected && !pageAllSelected;
                  }}
                  disabled={items.every((item) => !item.deletable)}
                  aria-label="Select every removable row on this page"
                  onChange={(event) => onTogglePage(event.target.checked)}
                />
              </th>
              <th className="col-safety">Label</th>
              <th>
                Name
                <ColumnResize label="Resize name" onPointerDown={(event) => resizeColumn("name", event)} />
              </th>
              <th aria-sort={sortKey === "path" ? (sortDir === "asc" ? "ascending" : "descending") : "none"}>
                <button className="sort" type="button" onClick={() => onSort("path")}>
                  Path{sortKey === "path" ? (sortDir === "asc" ? " ↑" : " ↓") : ""}
                </button>
                <ColumnResize label="Resize path" onPointerDown={(event) => resizeColumn("path", event)} />
              </th>
              <th>
                Why it is listed
                <ColumnResize label="Resize reason" onPointerDown={(event) => resizeColumn("reason", event)} />
              </th>
              <th
                className="col-size"
                aria-sort={sortKey === "size" ? (sortDir === "asc" ? "ascending" : "descending") : "none"}
              >
                <button className="sort" type="button" onClick={() => onSort("size")}>
                  Size{sortKey === "size" ? (sortDir === "desc" ? " ↓" : " ↑") : ""}
                </button>
                <ColumnResize label="Resize size" onPointerDown={(event) => resizeColumn("size", event)} />
              </th>
            </tr>
          </thead>
          <tbody>
            {items.length === 0 ? (
              <tr>
                <td className="empty-cell" colSpan={6}>
                  {scanning ? "Scanning…" : "No rows match this search and these filters."}
                </td>
              </tr>
            ) : (
              items.map((item, index) => {
                const on = selected.has(item.id);
                const shown = displayPath(item.path, home);
                return (
                  <tr
                    key={item.id}
                    className={`${on ? "on" : ""} ${item.id === activeId ? "active" : ""} ${item.protected ? "locked" : ""}`}
                    onClick={(event) => onRowClick(event, index, item)}
                    onContextMenu={(event) => onRowContext(event, index, item)}
                  >
                    <td className="col-check">
                      <input
                        type="checkbox"
                        checked={on}
                        disabled={!item.deletable}
                        aria-label={`Select ${item.title}`}
                        onClick={(event) => event.stopPropagation()}
                        onChange={() => onToggle(item, index)}
                      />
                    </td>
                    <td>
                      <span className={`badge ${badgeClass(item)}`}>{item.safety}</span>
                    </td>
                    <td className="col-name" title={item.title}>{item.title}</td>
                    <td className="col-path" title={shown}>{shown}</td>
                    <td className="col-reason" title={item.reason}>{item.reason}</td>
                    <td className="col-size">{formatBytes(item.bytes)}</td>
                  </tr>
                );
              })
            )}
          </tbody>
        </table>
      </div>
      <div className="pager">
        <span className="muted">
          {from}–{to} of {total}
        </span>
        <button className="btn" type="button" disabled={page <= 1} onClick={() => onPage(1)}>
          First
        </button>
        <button className="btn" type="button" disabled={page <= 1} onClick={() => onPage(page - 1)}>
          Previous
        </button>
        <span>
          Page {page} of {pageCount}
        </span>
        <button className="btn" type="button" disabled={page >= pageCount} onClick={() => onPage(page + 1)}>
          Next
        </button>
        <button className="btn" type="button" disabled={page >= pageCount} onClick={() => onPage(pageCount)}>
          Last
        </button>
      </div>
    </div>
  );
}

function ColumnResize({
  label,
  onPointerDown,
}: {
  label: string;
  onPointerDown: (event: PointerEvent<HTMLSpanElement>) => void;
}) {
  return (
    <span
      className="col-resize"
      role="separator"
      aria-orientation="vertical"
      aria-label={label}
      onPointerDown={onPointerDown}
      onClick={(event) => event.stopPropagation()}
    />
  );
}

function badgeClass(item: Item): string {
  if (item.protected) return "locked";
  if (!item.deletable) return "busy";
  if (item.caution) return "review";
  return "safe";
}
