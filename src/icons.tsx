import type { ReactNode } from "react";
import type { FilterId } from "./types";

export function Logo({ size = 32 }: { size?: number }) {
  return (
    <svg className="logo" width={size} height={size} viewBox="0 0 32 32" aria-hidden="true">
      <rect width="32" height="32" fill="#1c1e22" />
      <circle cx="16" cy="16" r="8.2" fill="none" stroke="#f7f8fa" strokeWidth="1.6" />
      <path
        d="M16 9.2a6.8 6.8 0 0 1 6.8 6.8"
        fill="none"
        stroke="#3d7eff"
        strokeWidth="2.2"
        strokeLinecap="round"
      />
      <circle cx="16" cy="16" r="1.7" fill="#3d7eff" />
    </svg>
  );
}

function MenuGlyph({ children }: { children: ReactNode }) {
  return (
    <svg className="nav-icon" viewBox="0 0 16 16" aria-hidden="true">
      {children}
    </svg>
  );
}

export function MenuIcon({ id }: { id: FilterId }) {
  switch (id) {
    case "all":
      return (
        <MenuGlyph>
          <rect x="2" y="2" width="5" height="5" rx="1" />
          <rect x="9" y="2" width="5" height="5" rx="1" />
          <rect x="2" y="9" width="5" height="5" rx="1" />
          <rect x="9" y="9" width="5" height="5" rx="1" />
        </MenuGlyph>
      );
    case "build":
      return (
        <MenuGlyph>
          <path d="M9.2 3.2l3.6 3.6" />
          <path d="M2.8 13.2l6.7-6.7 1.5 1.5-6.7 6.7H2.8v-1.5z" />
          <path d="M8.2 5.2l1.2-1.6 2.2 2.2-1.6 1.2" />
        </MenuGlyph>
      );
    case "dependencies":
      return (
        <MenuGlyph>
          <path d="M8 2.2l4.6 2.6v5.4L8 12.8 3.4 10.2V4.8L8 2.2z" />
          <path d="M8 2.4v10.2M3.6 4.9l4.4 2.5 4.4-2.5" />
        </MenuGlyph>
      );
    case "cache":
      return (
        <MenuGlyph>
          <ellipse cx="8" cy="4.2" rx="4.6" ry="1.7" />
          <path d="M3.4 4.2v3.2c0 .94 2.06 1.7 4.6 1.7s4.6-.76 4.6-1.7V4.2" />
          <path d="M3.4 7.4v3.2c0 .94 2.06 1.7 4.6 1.7s4.6-.76 4.6-1.7V7.4" />
        </MenuGlyph>
      );
    case "docker":
      return (
        <MenuGlyph>
          <rect x="2.2" y="2.2" width="5" height="5" rx="0.8" />
          <rect x="8.8" y="2.2" width="5" height="5" rx="0.8" />
          <path d="M3.4 9.2h9.2v3.4a1.2 1.2 0 0 1-1.2 1.2H4.6a1.2 1.2 0 0 1-1.2-1.2V9.2z" />
        </MenuGlyph>
      );
    case "temporary":
      return (
        <MenuGlyph>
          <circle cx="8" cy="8" r="5.2" />
          <path d="M8 5.1V8l2.1 1.4" />
        </MenuGlyph>
      );
    case "trash":
      return (
        <MenuGlyph>
          <path d="M3.2 4.4h9.6" />
          <path d="M6.2 4.4V3.2h3.6v1.2" />
          <path d="M4.4 4.4l.6 8.2h6l.6-8.2" />
        </MenuGlyph>
      );
    case "disk":
      return (
        <MenuGlyph>
          <ellipse cx="8" cy="4.4" rx="4.8" ry="1.8" />
          <path d="M3.2 4.4v7.2c0 1 2.15 1.8 4.8 1.8s4.8-.8 4.8-1.8V4.4" />
          <path d="M3.2 8c0 1 2.15 1.8 4.8 1.8s4.8-.8 4.8-1.8" />
        </MenuGlyph>
      );
    case "logs":
      return (
        <MenuGlyph>
          <path d="M4 2.6h5.2L12.6 6v7.2a1.2 1.2 0 0 1-1.2 1.2H4.6A1.2 1.2 0 0 1 3.4 13.2V3.8A1.2 1.2 0 0 1 4.6 2.6H4z" />
          <path d="M9 2.8V6h3.2" />
          <path d="M5.4 8.4h5.2M5.4 10.6h3.6" />
        </MenuGlyph>
      );
    case "simulator":
      return (
        <MenuGlyph>
          <rect x="4" y="1.8" width="8" height="12.4" rx="1.6" />
          <path d="M7 12.6h2" />
        </MenuGlyph>
      );
    case "protected":
      return (
        <MenuGlyph>
          <rect x="3.2" y="7" width="9.6" height="6.6" rx="1.2" />
          <path d="M5.4 7V5.4a2.6 2.6 0 0 1 5.2 0V7" />
        </MenuGlyph>
      );
  }
}
