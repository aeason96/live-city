// Icons for the HUD: small line drawings on a 24 px grid, drawn for Live
// City. A button asks for one with `data-icon="name"`; buttons without one
// (or with a name not listed here) get a round badge with their first letter,
// so a new tool works before it has its own icon.

const ICONS: Record<string, string> = {
  look: `<path d="M12 3v18M3 12h18"/><path d="M12 3l-3 3M12 3l3 3M12 21l-3-3M12 21l3-3M3 12l3-3M3 12l3 3M21 12l-3-3M21 12l-3 3"/>`,
  // A magnifying glass over a lot.
  inspect: `<circle cx="10.5" cy="10.5" r="6"/><path d="M15 15l6 6"/><path d="M8 12.5v-4h5v4"/>`,
  street: `<path d="M8 3L6 21M16 3l2 18"/><path d="M12 4v3M12 10.5v3M12 17v3"/>`,
  avenue: `<path d="M5 3L2 21M19 3l3 18"/><path d="M12 3v18"/><path d="M8.5 5v2.5M8 11v2.5M7.5 17v2.5M15.5 5v2.5M16 11v2.5M16.5 17v2.5"/>`,
  carfree: `<circle cx="13" cy="4.5" r="1.8"/><path d="M11 21l2-6-3-3 1-4 3 3 3 1"/><path d="M10 12l-3 2v3"/><path d="M13 15l2 6"/>`,
  // Two building walls close together, a lantern hung between them.
  alley: `<path d="M3 21V5l5-2v18M21 21V5l-5-2v18"/><path d="M8 8h3.5M16 8h-3.5"/><rect x="10.5" y="9" width="3" height="4" rx="1.5"/><path d="M12 13.5V15M10 21l1-4M14 21l-1-4"/>`,
  expressway: `<path d="M4 3L1.5 21M20 3l2.5 18"/><path d="M9 21V9M6 12l3-3 3 3"/><path d="M15 3v12M12 12l3 3 3-3"/>`,
  // A tree on a lawn, a bench beside it.
  park: `<circle cx="9" cy="8" r="5"/><path d="M9 13v8M3 21h18"/><path d="M15 17h6M16 17v4M20 17v4"/>`,
  // A schoolhouse with a bell turret.
  school: `<path d="M3 21h18M5 21V11l7-4 7 4v10"/><path d="M12 7V3l3 1.2-3 1.2"/><path d="M10 21v-4h4v4M7.5 13h2M14.5 13h2"/>`,
  // A taller school block with a clock over the door.
  high_school: `<path d="M3 21h18M5 21V7h14v14"/><circle cx="12" cy="10.5" r="2"/><path d="M12 9.5v1l.8.5"/><path d="M10 21v-4h4v4M7.5 15h2M14.5 15h2M7.5 4h9"/>`,
  // A mortarboard over a columned front.
  college: `<path d="M3 21h18M5 21v-8M9.7 21v-8M14.3 21v-8M19 21v-8M4 13h16"/><path d="M12 3l8 3.5-8 3.5-8-3.5z"/><path d="M18 7.5v3"/>`,
  // Books on a shelf.
  library: `<path d="M3 21h18"/><rect x="4" y="6" width="3.5" height="15"/><rect x="8.5" y="4" width="3.5" height="17"/><path d="M13.5 7.5l3.4-.9 3.6 13.6-3.4.9z"/>`,
  // A medical cross in a rounded square.
  clinic: `<rect x="3.5" y="3.5" width="17" height="17" rx="4"/><path d="M12 7.5v9M7.5 12h9"/>`,
  remove: `<path d="M4 7h16M9 7V4.5h6V7"/><path d="M6 7l1 13h10l1-13"/><path d="M10 11v6M14 11v6"/>`,
  tram: `<path d="M9 3h6M12 3v3"/><rect x="6" y="6" width="12" height="11" rx="2.5"/><path d="M6 12h12"/><path d="M8 20l2-3M16 20l-2-3"/><circle cx="9" cy="14.5" r=".6"/><circle cx="15" cy="14.5" r=".6"/>`,
  bus: `<rect x="4" y="3.5" width="16" height="14" rx="3"/><path d="M4 11h16M8 3.5v7.5"/><path d="M6.5 17.5V20M17.5 17.5V20"/><circle cx="8" cy="14.5" r=".6"/><circle cx="16" cy="14.5" r=".6"/>`,
  metro: `<path d="M3 20h18"/><path d="M5 20V10a7 7 0 0 1 14 0v10"/><path d="M8.5 16V9.5l3.5 4 3.5-4V16"/>`,
  signal: `<rect x="8.5" y="2.5" width="7" height="15" rx="2.5"/><circle cx="12" cy="6.3" r="1.3"/><circle cx="12" cy="10" r="1.3"/><circle cx="12" cy="13.7" r="1.3"/><path d="M12 17.5V21.5M9 21.5h6"/>`,
  undo: `<path d="M9 14L4 9l5-5"/><path d="M4 9h10a6 6 0 0 1 0 12h-3"/>`,
  traffic: `<path d="M3.5 17a8.5 8.5 0 0 1 17 0"/><path d="M12 17l4.5-5"/><circle cx="12" cy="17" r="1.2"/><path d="M6 13l1 .6M12 8.5V10M18 13l-1 .6"/>`,
  lines: `<circle cx="5" cy="6" r="2"/><circle cx="19" cy="7" r="2"/><circle cx="12" cy="18" r="2"/><path d="M7 6.2l10 .7M6 8l5 8.3M18 9l-5 7.5"/>`,
  city: `<path d="M3 21h18"/><path d="M5 21V10l5-3v14"/><path d="M10 21V4l9 4v13"/><path d="M13 9h3M13 12.5h3M13 16h3"/>`,
  policies: `<path d="M4 6h9M17 6h3M4 12h3M11 12h9M4 18h11M19 18h1"/><circle cx="15" cy="6" r="2"/><circle cx="9" cy="12" r="2"/><circle cx="17" cy="18" r="2"/>`,
  play: `<path d="M8 5.5v13l10.5-6.5z" fill="currentColor"/>`,
  pause: `<path d="M8 5v14M16 5v14" stroke-width="3.2"/>`,
  dice: `<rect x="4" y="4" width="16" height="16" rx="3.5"/><circle cx="9" cy="9" r=".9" fill="currentColor"/><circle cx="15" cy="15" r=".9" fill="currentColor"/><circle cx="15" cy="9" r=".9" fill="currentColor"/><circle cx="9" cy="15" r=".9" fill="currentColor"/>`,
  blank: `<rect x="4" y="4" width="16" height="16" rx="3"/><path d="M12 9v6M9 12h6"/>`,
  town: `<path d="M3 20h18"/><path d="M4 20v-7l4-3 4 3v7"/><path d="M12 20V8l4-3 4 3v12"/><path d="M7 20v-3h2v3M15 11h2M15 14h2"/>`,
  menu: `<path d="M4 7h16M4 12h16M4 17h10"/>`,
  close: `<path d="M6 6l12 12M18 6L6 18"/>`,
  check: `<path d="M5 12.5l4.5 4.5L19 7.5"/>`,
  stop: `<rect x="6" y="6" width="12" height="12" rx="2"/>`,
  save: `<path d="M5 4h11l3 3v13H5z"/><path d="M8 4v5h7V4"/><rect x="8" y="13" width="8" height="7"/>`,
  download: `<path d="M12 4v11M7.5 10.5L12 15l4.5-4.5"/><path d="M4 16v4h16v-4"/>`,
  report: `<path d="M5 21V4"/><path d="M5 4.5h11.5l-2.5 4 2.5 4H5"/>`,
  share: `<path d="M12 15V3.5M8 7.5l4-4 4 4"/><path d="M8.5 11H6v9.5h12V11h-2.5"/>`,
  upload: `<path d="M12 15V4M7.5 8.5L12 4l4.5 4.5"/><path d="M4 16v4h16v-4"/>`,
  resume: `<path d="M3.5 12a8.5 8.5 0 1 0 2.5-6"/><path d="M3.5 3.5V8H8"/><path d="M10.5 9v6l4.5-3z" fill="currentColor"/>`,
};

/** The inline SVG for `name`, or "" if there is none. */
export function icon(name: string): string {
  const body = ICONS[name];
  if (!body) return "";
  return `<svg class="icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${body}</svg>`;
}

/**
 * Dresses every `button[data-icon]` and `[data-tool]` button under `root`:
 * an icon, the label in a span, and the button's `title` moved to a styled
 * tooltip (`data-tip`) so the browser's own tooltip does not show twice.
 * Safe to call again on buttons added later.
 */
export function decorate(root: ParentNode = document) {
  for (const b of root.querySelectorAll<HTMLButtonElement>("button[data-icon], #tools button[data-tool]")) {
    if (b.dataset.decorated) continue;
    b.dataset.decorated = "1";
    const label = b.textContent?.trim() ?? "";
    const svg = icon(b.dataset.icon ?? "");
    const art = svg || `<span class="icon badge" aria-hidden="true">${label.slice(0, 1)}</span>`;
    b.innerHTML = `${art}<span class="lbl">${label}</span>`;
    if (b.title) {
      b.dataset.tip = b.title;
      if (!b.getAttribute("aria-label")) b.setAttribute("aria-label", `${label}: ${b.title}`);
      b.removeAttribute("title");
    }
  }
}

/** Sets the label of a button that `decorate` dressed (or a plain one). */
export function setLabel(b: HTMLElement, text: string) {
  const lbl = b.querySelector(".lbl");
  if (lbl) lbl.textContent = text;
  else b.textContent = text;
}
