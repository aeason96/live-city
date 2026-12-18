// Messages between the page and the simulation worker.
import type { SaveSummary } from "./saves";
import type { TerrainData } from "./terrain";

export type ToWorker =
  | {
      type: "init";
      seed: number;
      /** A blank map, a town generated on the land, or the classic flat demo grid. */
      kind: "blank" | "demo" | "classic";
      /** Land for a blank map or generated town: 0 flat, 1 hills, 2 river valley, 3 lakes, 4 highlands, 5 coast. */
      landform?: number;
    }
  /**
   * A road of `kind`. `shape` and `points` as in the simulation's
   * `Sim.draw_shape`: 0 straight [x1, y1, x2, y2], 1 curve
   * [x1, y1, bend x, bend y, x2, y2], 2 freeform [x1, y1, x2, y2, ...],
   * 3 circle [cx, cy, radius].
   */
  | { type: "drawShape"; shape: number; points: number[]; kind: number }
  | { type: "undo" }
  | { type: "addLine"; vehicle: number; stops: number[]; headway: number }
  | { type: "removeLine"; index: number }
  /** Places a station for `vehicle` (0 bus, 1 tram, 2 metro) at `node`. */
  | { type: "placeStation"; vehicle: number; node: number }
  /** A station beside the street pointed at, where it fits: see `Sim.place_station_at`. */
  | { type: "placeStationAt"; vehicle: number; x: number; y: number }
  /** Where such a station would stand: see `Sim.station_site`. Changes nothing. */
  | { type: "stationSite"; vehicle: number; x: number; y: number; key: string }
  /** Removes station `index` and the lines that start or end there. */
  | { type: "removeStation"; index: number }
  /** Asks the way a line through `stops` would run, for the preview. */
  | { type: "linePath"; vehicle: number; stops: number[]; key: string }
  /** The lot inspector's report on the lot under (x, y), in metres. */
  | { type: "inspectLot"; x: number; y: number }
  /** Makes the lot under (x, y) a park (`on`), or gives a park back to developers. */
  | { type: "park"; x: number; y: number; on: boolean }
  /** A dragged park stroke, [x0, y0, x1, y1, ...]: each point laid out (or cleared) in order, answered once. */
  | { type: "parkStroke"; points: number[]; on: boolean }
  /**
   * Puts the city's `kind` (2 school, 3 library, 4 clinic, 5 high school, 6 college) on the lot
   * under (x, y); if that lot already holds one, gives it back to
   * developers instead.
   */
  | { type: "public"; x: number; y: number; kind: number }
  | { type: "grow"; days: number }
  | { type: "traffic" }
  /** Grow one day, then plan and drive its traffic. */
  | { type: "day" }
  | { type: "policy"; name: string; value: number }
  /**
   * Who is moving at `t` (ms) on traffic day `day`, each trip slowed
   * `slow` times. `day` may be the one before the worker's latest, which
   * is worked out ahead in the evening.
   */
  | { type: "movers"; t: number; slow: number; day: number }
  | { type: "street"; a: number; b: number; kind: number }
  /** Switch the traffic lights at a junction on or off. */
  | { type: "signal"; node: number }
  /**
   * Save the city. The worker fills in the city's own numbers (day,
   * people, households, buildings) and answers with `saved`, echoing `key`.
   */
  | { type: "save"; key: string; summary: Omit<SaveSummary, "day" | "people" | "households" | "buildings"> }
  /**
   * Replace the city with one from a save file, or a layout file (JSON,
   * see crates/sim/src/layout.rs) built on day 0. On success the worker
   * answers `loaded`, then sends the network, policies and state as for
   * a new city; on failure an `error`, and the old city stays.
   */
  | { type: "load"; bytes: Uint8Array }
  /** The city's layout file (readable JSON: streets, stations, lines, policies), named `name`. */
  | { type: "layout"; name: string };

export interface Line {
  name: string;
  vehicle: "bus" | "tram" | "metro" | "rail";
  /** Stops, by node. */
  nodes: number[];
  /** Every node the vehicles pass, stops included: buses and trams follow the streets. */
  path: number[];
}

/** A transit station the player placed; every line starts at one. */
export interface Station {
  node: number;
  vehicle: "bus" | "tram" | "metro";
  /** For a station placed beside its street: the way it faces along it, standing on its right. */
  dir?: [number, number];
  /** The ground it takes, [x0, y0, .. x3, y3] metres; empty if it has no street. */
  outline?: number[];
}

/** A line as the player drew it. */
export interface DrawnLine {
  name: string;
  vehicle: "bus" | "tram" | "metro";
  stops: number[];
  headway_min: number;
}

export interface TrafficStats {
  day: number;
  trips: number;
  car_trips: number;
  mean_car_minutes: number;
  congestion_index: number;
}

/** What holds the town back (see `Sim.limits_json`): each limit 0 (binds hard) to 1 (no limit). */
export interface Limits {
  jobs: number;
  skilled_workers: number;
  services: number;
  traffic: number;
  money: number;
  /** Firms are still hiring or coming. */
  growing: boolean;
  holding: "jobs" | "skilled_workers" | "services" | "traffic" | "money";
}

export interface Budget {
  income: number;
  spending: number;
  balance: number;
}

/** Floor area or rent per use, keyed like the simulation's uses. */
export type PerUse = { housing: number; retail: number; office: number; workshop: number; civic: number };

/** A building on a lot, as the lot inspector reports it. */
/** `home_m2` is the size of each home in a building of large homes, else 0. */
export type LotBuilding = { floors: number; footprint_m2: number; floor_m2: PerUse; parking: number; home_m2: number };

/** A project a developer could build: whole-project value and cost. */
export type LotProposal = LotBuilding & { detached: boolean; value: number; cost: number; margin: number };

/** What a developer sees on a lot today: `Sim.lot_report`. */
export type LotReport = {
  lot: number;
  verdict: "stays" | "would_replace" | "would_build" | "too_thin" | "holds_out" | "nothing_fits" | "public";
  area_m2: number;
  /** Yearly rent per m², after scarcity. */
  rent: PerUse;
  scarcity: PerUse;
  required_margin: number;
  site_cost_share: number;
  pioneer: boolean;
  rent_rise_needed: number;
  /** What parks within a short walk add to the yearly rent of a m² of home, before scarcity. */
  park_rent: number;
  /** What schools, libraries and clinics within a walk add, likewise. */
  service_rent: number;
  /** Traffic noise at the lot's street corner, dB (yesterday's traffic, plus each street's usual through traffic). */
  noise_db: number;
  /** What that noise takes off the yearly rent of a m² of home. */
  noise_rent: number;
  /** What the city keeps on the lot, if anything. */
  public: "park" | "school" | "library" | "clinic" | "high_school" | "college" | null;
  proposal: LotProposal | null;
  standing: (LotBuilding & { built_day: number }) | null;
};

export type FromWorker =
  | {
      /** The whole network, sent at start and after every edit. */
      type: "network";
      /** Node coordinates in metres, [x0, y0, x1, y1, ...]. */
      positions: Float32Array;
      /** [from, to, kind, edge] per street segment. */
      streets: Uint32Array;
      /** Height of every node in metres; empty on flat land. */
      heights: Float32Array;
      /** 1 for each street segment that is a bridge. */
      bridges: Uint8Array;
      /** [node, from, phase] per signalised approach: see `Sim.signals`. */
      signals: Uint32Array;
      /** The parks as the streets left them (see `Sim.parks`): a new street can cut a park's lot. */
      parks: Float32Array<ArrayBufferLike>;
      /** The land, sent with a new city (not after edits); absent when flat. */
      terrain?: TerrainData;
      /** After an edit, the ground's heights as graded to the new streets; absent when flat. */
      ground?: Float32Array;
      lines: Line[];
      drawn: DrawnLine[];
      stations: Station[];
      /** 8 floats per lot: see `Sim.lots`. */
      lots: Float32Array;
      /** How the city builds on a lot: see `Sim.public_forms`. */
      publicForms: number[];
      canUndo: boolean;
      editable: boolean;
      worldSize: number;
      /** True when this follows an edit (not a new city). */
      edit: boolean;
      /** For an edit: false if it changed nothing (e.g. a road whose ends snapped together). */
      ok?: boolean;
    }
  | {
      type: "state";
      day: number;
      households: number;
      people: number;
      /** 18 floats per building, see crates/wasm. */
      buildings: Float32Array;
      /**
       * Today's move-ins, 3 numbers each: seconds after midnight,
       * households, people. `households` and `people` already count them.
       */
      arrivals: number[];
      /** 8 floats per park: its lot's corners, see `Sim.parks`. */
      parks: Float32Array;
      budget: Budget;
      limits: Limits;
      /** Present after a traffic day. */
      traffic?: { stats: TrafficStats; volume: Uint32Array };
      /** Wall time the step took, for the status line. */
      ms: number;
    }
  | { type: "policies"; values: Record<string, number> }
  /**
   * After a park edit: the buildings and parks now, and whether anything
   * changed. Today's traffic carries on as it was.
   */
  | { type: "land"; buildings: Float32Array; parks: Float32Array; lots: Float32Array; ok: boolean; budget: Budget }
  /** The lot inspector's answer: the lot's corners (metres) and report, or none under that point. */
  | { type: "lot"; outline: number[]; report: LotReport | null }
  | {
      type: "movers";
      t: number;
      /** 5 floats per car: x, y, dir_x, dir_y, id. */
      cars: Float32Array;
      /** 6 floats per person: x, y, dir_x, dir_y, mode (0 walking, 1 cycling), id. */
      people: Float32Array;
      /** 5 floats per vehicle: x, y, dir_x, dir_y, kind (0 bus, 1 tram, 2 metro, 3 rail). */
      transit: Float32Array;
      /** Per signalised approach: 0 green, 1 amber, 2 red. */
      lights: Uint8Array;
    }
  /** The way asked for with `linePath`; empty if the line cannot run. */
  | { type: "linePath"; key: string; path: number[] }
  /** The answer to `stationSite`: see `Sim.station_site`; empty if no street is near. */
  | { type: "stationSite"; key: string; site: number[] }
  | { type: "saved"; key: string; summary: SaveSummary; bytes: Uint8Array }
  | { type: "layout"; name: string; json: string }
  /** A save file was read; `summary` is what it says about itself. */
  | { type: "loaded"; summary: SaveSummary }
  | { type: "error"; message: string };
