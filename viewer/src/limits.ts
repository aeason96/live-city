// The limit readout: what holds the town back, like a city builder's
// demand meter. The simulation decides (crates/sim/src/limits.rs); this
// only words and draws it.
import type { Limits } from "./protocol";

type Key = Limits["holding"];

/** Each limit's name and what the player can do about it, in the order shown. */
export const LIMITS: { key: Key; name: string; hint: string }[] = [
  {
    key: "jobs",
    name: "Jobs",
    hint: "Firms have come as far as the town draws them. A tram or rail line to the region's jobs lifts it most.",
  },
  {
    key: "skilled_workers",
    name: "Skilled workers",
    hint: "Few residents have a degree. High schools and a college bring the firms that need graduates.",
  },
  {
    key: "services",
    name: "Services",
    hint: "Many homes have no school, library or clinic within a walk. Build them where people live.",
  },
  {
    key: "traffic",
    name: "Traffic",
    hint: "Jams cost firms time and goods. Add crossings, avenues or transit where the queues are.",
  },
  {
    key: "money",
    name: "Money",
    hint: "The city spends more than it raises and is cutting back. Raise taxes or spend less.",
  },
];

const GROWING = "Firms are still hiring: the town is growing toward its limits.";

/** The chip's word, its tone and its tooltip. */
export function limitChip(l: Limits): { text: string; trend?: "up" | "down"; title: string } {
  const held = LIMITS.find((x) => x.key === l.holding)!;
  if (l.growing) return { text: "Growing", trend: "up", title: `${GROWING} Next limit: ${held.name.toLowerCase()}.` };
  return { text: held.name, trend: "down", title: `Held back by ${held.name.toLowerCase()}. ${held.hint}` };
}

/** Fills the city panel's list: a meter per limit, the holding one marked. */
export function showLimits(list: HTMLElement, note: HTMLElement, l: Limits) {
  const held = LIMITS.find((x) => x.key === l.holding)!;
  note.textContent = l.growing ? `${GROWING} Next limit: ${held.name.toLowerCase()}.` : `Held back by ${held.name.toLowerCase()}. ${held.hint}`;
  list.replaceChildren(
    ...LIMITS.map(({ key, name, hint }) => {
      const li = document.createElement("li");
      li.dataset.limit = key;
      li.title = hint;
      li.classList.toggle("holding", key === l.holding);
      const label = document.createElement("span");
      label.textContent = name;
      const meter = document.createElement("i");
      meter.style.setProperty("--v", `${Math.round(Math.max(0, Math.min(1, l[key])) * 100)}%`);
      li.append(label, meter);
      return li;
    }),
  );
}
