// Messages between the page and the simulation worker.

export type ToWorker =
  | { type: "init"; seed: number }
  | { type: "grow"; days: number }
  | { type: "traffic" }
  | { type: "policy"; name: string; value: number }
  | { type: "movers"; t: number }
  | { type: "street"; a: number; b: number; kind: number };

export interface Line {
  name: string;
  vehicle: "bus" | "tram" | "metro" | "rail";
  nodes: number[];
}

export interface TrafficStats {
  day: number;
  trips: number;
  car_trips: number;
  mean_car_minutes: number;
  congestion_index: number;
}

export interface Budget {
  income: number;
  spending: number;
  balance: number;
}

export type FromWorker =
  | {
      type: "static";
      /** Node coordinates in metres, [x0, y0, x1, y1, ...]. */
      positions: Float32Array;
      /** [from, to, kind, edge] per street segment. */
      streets: Uint32Array;
      lines: Line[];
    }
  | {
      type: "state";
      day: number;
      households: number;
      people: number;
      /** 9 floats per building, see crates/wasm. */
      buildings: Float32Array;
      budget: Budget;
      /** Present after a traffic day. */
      traffic?: { stats: TrafficStats; volume: Uint32Array };
      /** Wall time the step took, for the status line. */
      ms: number;
    }
  | { type: "streets"; streets: Uint32Array }
  | { type: "policies"; values: Record<string, number> }
  | {
      type: "movers";
      t: number;
      /** 4 floats per car: x, y, dir_x, dir_y. */
      cars: Float32Array;
      /** 5 floats per vehicle: x, y, dir_x, dir_y, kind (0 bus, 1 tram, 2 metro, 3 rail). */
      transit: Float32Array;
    }
  | { type: "error"; message: string };
