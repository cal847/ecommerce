// Type converstion between backend and frontend

export type Uuid = string;
export type IsoDate = string; // ISO 8601 timestamp, as sent by the API
export type Cents = number; // integer cents (KES 60 = 6000). Display with formatKes()

export interface Page<T> {
  items: T[];
  page: number;
  per_page: number;
  total: number;
}

export interface Ok {
  ok: true;
}