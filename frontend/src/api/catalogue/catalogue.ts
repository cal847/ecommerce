import { api } from "../auth/client";
import type { Cents, IsoDate, Page, Uuid } from "../types";

export type ProductSort = "newest" | "price_asc" | "price_desc" | "name";

export interface ListProductsParams {
  q?: string; // searches name and description; the backend caps it at 100 characters
  category?: string;
  min_price_cents?: Cents;
  max_price_cents?: Cents;
  in_stock?: boolean;
  sort?: ProductSort;
  page?: number;
  per_page?: number; // the backend clamps this to 1-50
}

/** A card in a product listing. */
export interface ProductSummary {
  id: Uuid;
  name: string;
  slug: string;
  category_id: Uuid | null;
  is_active: boolean;
  min_price_cents: Cents;
  max_price_cents: Cents;
  available: number;
  image_url: string | null;
}

/** What a shopper may buy. Raw stock is never exposed, only `available`. */
export interface PublicVariant {
  id: Uuid; 
  name: string; 
  price_cents: Cents;
  available: number;
}

export interface ProductImage {
  id: Uuid;
  product_id: Uuid;
  url: string;
  position: number;
}

export interface ProductDetail {
  id: Uuid;
  category_id: Uuid | null;
  name: string;
  slug: string;
  description: string | null;
  is_active: boolean;
  created_at: IsoDate;
  updated_at: IsoDate;
  variants: PublicVariant[]; 
  images: ProductImage[];
}

export interface Category {
  id: Uuid;
  parent_id: Uuid | null;
  name: string;
  slug: string;
}

export interface CategoryNode extends Category {
  children: CategoryNode[];
}

/** `signal` lets a search box cancel the previous request when the user keeps typing. */
export const listProducts = (params: ListProductsParams = {}, signal?: AbortSignal) =>
  api.get<Page<ProductSummary>>("/products", { query: { ...params }, auth: false, signal });

export const getProduct = (slug: string, signal?: AbortSignal) =>
  api.get<ProductDetail>(`/products/${encodeURIComponent(slug)}`, { auth: false, signal });

export const listCategories = (signal?: AbortSignal) =>
  api.get<Category[]>("/categories", { auth: false, signal });

// ---------- helpers ----------

/** Turns the flat list into a tree for menus. A category whose parent is missing becomes a root. */
export function buildCategoryTree(categories: Category[]): CategoryNode[] {
  const nodes = new Map<Uuid, CategoryNode>(categories.map((c) => [c.id, { ...c, children: [] }]));
  const roots: CategoryNode[] = [];
  for (const node of nodes.values()) {
    const parent = node.parent_id ? nodes.get(node.parent_id) : undefined;
    (parent ? parent.children : roots).push(node);
  }
  return roots;
}

/** "Ksh 60" when every variant costs the same, otherwise "from Ksh 60". */
export const hasPriceRange = (p: Pick<ProductSummary, "min_price_cents" | "max_price_cents">) =>
  p.min_price_cents !== p.max_price_cents;

export const isSoldOut = (p: Pick<ProductSummary, "available">) => p.available <= 0;

/** How many of a variant can go in a cart: the availability, capped at the per-line limit. */
export const MAX_QTY_PER_LINE = 20;
export const maxOrderable = (v: Pick<PublicVariant, "available">) => Math.max(0, Math.min(v.available, MAX_QTY_PER_LINE));

export const firstInStockVariant = (p: Pick<ProductDetail, "variants">) => p.variants.find((v) => v.available > 0);