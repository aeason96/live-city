// The lot inspector's card: a developer's sums for one lot, as the
// simulation reports them (`Sim.lot_report`). Words and numbers only; the
// rules that produce them live in the simulation.
import type { LotBuilding, LotProposal, LotReport, PerUse } from "./protocol";

const USE_WORDS: [keyof PerUse, string][] = [
  ["housing", "homes"],
  ["retail", "shops"],
  ["office", "offices"],
  ["workshop", "workshops"],
  ["civic", "civic"],
];

const pct = (x: number) => `${Math.round(x * 100)}%`;
const money = (x: number) => (Math.abs(x) >= 1e6 ? `$${(x / 1e6).toFixed(1)}M` : `$${Math.round(x / 1e3)}k`);

/** "3-storey: 540 m² homes, 180 m² shops", "2-storey house" or "large 2-storey house". */
export function describe(b: LotBuilding & { detached?: boolean }): string {
  if (b.home_m2 > 75) return `large ${b.floors}-storey house of ${Math.round(b.home_m2)} m²`;
  if (b.detached) return `${b.floors}-storey house`;
  const uses = USE_WORDS.filter(([k]) => b.floor_m2[k] > 0).map(([k, w]) => `${Math.round(b.floor_m2[k])} m² ${w}`);
  return `${b.floors}-storey: ${uses.join(", ")}`;
}

function sums(p: LotProposal, need: number): string {
  return `worth ${money(p.value)}, costs ${money(p.cost)}: margin ${pct(p.margin)} against ${pct(need)} needed`;
}

/** One-paragraph answer: what is here and why. */
export function verdict(r: LotReport): string {
  const need = r.required_margin;
  const p = r.proposal;
  switch (r.verdict) {
    case "stays":
      return `${describe(r.standing!)}, built on day ${r.standing!.built_day}. Nothing would pay enough more to replace it.`;
    case "would_replace":
      return `${describe(r.standing!)}, built on day ${r.standing!.built_day}. A developer would replace it with ${describe(p!)} (${sums(p!, need)}).`;
    case "would_build":
      return `Empty. A developer would build ${describe(p!)} here (${sums(p!, need)}) when they next look at it, while demand lasts.`;
    case "nothing_fits":
      return "Empty. Nothing fits under today's rules: the lot is too small, or parking would take all of it.";
    case "too_thin": {
      let s = `Empty. Nothing pays here yet: the best project, ${describe(p!)}, earns too thin a margin (${sums(p!, need)}).`;
      if (r.rent_rise_needed > 0) s += ` Rents would have to be ${pct(r.rent_rise_needed)} higher for anything to pay here.`;
      return s;
    }
    case "public":
      switch (r.public) {
        case "school":
          return "A school the city runs. Children who live nearest it go there; families pay more to live within a walk of it.";
        case "library":
          return "A library the city runs. People come in their free time and on errands; homes within a walk are worth more for it.";
        case "clinic":
          return "A clinic the city runs. People come here on errands; homes within a walk are worth more for it.";
        default:
          return "A park. The city keeps it for everyone, so no developer can buy it; homes a short walk away are worth more for it.";
      }
    case "holds_out":
      return `Empty. ${describe(p!)} would pay (${sums(p!, need)}), but the owner holds out: a building at least twice the size would pay if rents rose a few percent.`;
  }
}

/** Fills `el` with the report, or a note that no lot is there. */
export function showLot(el: HTMLElement, r: LotReport | null) {
  el.replaceChildren();
  const para = (text: string, cls?: string) => {
    const p = document.createElement("p");
    p.textContent = text;
    if (cls) p.className = cls;
    el.append(p);
  };
  if (!r) {
    para("No lot there. Click a lot along a street.", "hint");
    return;
  }
  para(`Lot ${r.lot} · ${Math.round(r.area_m2)} m²`, "lot-title");
  para(verdict(r));
  const table = document.createElement("table");
  table.className = "lot-rents";
  table.innerHTML = "<thead><tr><th></th><th>Rent / m² / yr</th><th>Demand</th></tr></thead>";
  const body = document.createElement("tbody");
  for (const [k, w] of USE_WORDS) {
    if (k === "civic") continue;
    const tr = document.createElement("tr");
    const s = r.scarcity[k];
    const demand = s === 0 ? "none" : s > 1.05 ? "short of space" : s < 0.95 ? "space to spare" : "balanced";
    for (const text of [w[0].toUpperCase() + w.slice(1), `$${Math.round(r.rent[k])}`, demand]) {
      const td = document.createElement("td");
      td.textContent = text;
      tr.append(td);
    }
    body.append(tr);
  }
  table.append(body);
  el.append(table);
  if (r.neighbourhood >= 1.02) para(`More people want to live in this neighbourhood than it has homes for: homes here let for ${pct(r.neighbourhood - 1)} more.`, "hint");
  else if (r.neighbourhood <= 0.98) para(`This neighbourhood has more homes than people want here: homes let for ${pct(1 - r.neighbourhood)} less.`, "hint");
  if (r.park_rent >= 1) para(`Parks within a short walk add $${Math.round(r.park_rent)} a year to each m² of home here.`, "hint");
  if (r.noise_rent >= 1) para(`Traffic noise here is ${Math.round(r.noise_db)} dB: it takes $${Math.round(r.noise_rent)} a year off each m² of home.`, "hint");
  else if (r.noise_db > 0) para(`Traffic noise here is ${Math.round(r.noise_db)} dB: quiet enough not to touch rents.`, "hint");
  if (r.service_rent >= 1) para(`Schools, libraries and clinics within a walk add $${Math.round(r.service_rent)} a year to each m² of home here.`, "hint");
  const site: string[] = [];
  if (r.site_cost_share > 0.001) site.push(`building here costs ${pct(r.site_cost_share)} extra`);
  if (r.pioneer) site.push("it would be the first building on this stretch of street");
  if (site.length) para(`Site: ${site.join("; ")}.`, "hint");
}
