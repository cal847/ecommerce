import type { Category, ListProductsParams, ProductImage, ProductSummary } from "../catalogue/catalogue";
import { api } from "../auth/client";
import { ApiError } from "../errors";
import type { Cents, IsoDate, Page, Uuid } from "../types";

// ---------- shapes (admins see raw stock and SKUs) ----------

export interface AdminVariant {
  id: Uuid;
  product_id: Uuid;
  sku: string;
  name: string;
  price_cents: Cents;
  stock_on_hand: number;
  is_active: boolean;
  created_at: IsoDate;
}

export interface AdminProduct {
  id: Uuid;
  category_id: Uuid | null;
  name: string;
  slug: string;
  description: string | null;
  is_active: boolean;
  created_at: IsoDate;
  updated_at: IsoDate;
}

export interface AdminProductDetail extends AdminProduct {
  variants: AdminVariant[];
  images: ProductImage[];
}

export interface VariantInput {
  sku: string;
  name: string; 
  price_cents: Cents; 
  stock_on_hand: number;
}

export interface CreateProductInput {
  name: string;
  description?: string;
  category_id?: Uuid;
  variants: VariantInput[];
  image_urls?: string[];
}

export interface UpdateProductInput {
  name?: string;
  description?: string;
  category_id?: Uuid;
  is_active?: boolean;
}

export interface UpdateVariantInput {
  name?: string;
  price_cents?: Cents;
  is_active?: boolean;
}

export type StockReason = "restock" | "adjustment" | "damage" | "return";

export interface StockAdjustment {
  delta: number;
  reason: StockReason;
  note: string; 
}

export interface StockResult {
  variant_id: Uuid;
  stock_on_hand: number;
}

export interface CategoryInput {
  name: string;
  parent_id?: Uuid;
}

// ---------- validation (the server checks all of this again) ----------

export const LIMITS = {
  productName: 200,
  description: 5000,
  variantName: 100,
  categoryName: 100,
  variants: 50,
  images: 10,
  imageUrl: 2048,
  price: 100_000_000,
  startingStock: 1_000_000,
  stockDelta: 1_000_000,
  note: 500,
} as const;

const invalid = (message: string) => new ApiError(422, "validation_failed", message);
const count = (s: string) => [...s].length;

function text(field: string, value: string, max: number): string {
  const t = value.trim();
  if (count(t) < 1 || count(t) > max) throw invalid(`${field} must be 1-${max} characters.`);
  return t;
}

export function validatePriceCents(cents: number): void {
  if (!Number.isInteger(cents) || cents <= 0 || cents > LIMITS.price || cents % 100 !== 0) {
    throw invalid("Price must be a whole number of shillings, for example 60 and not 60.50.");
  }
}

export function validateImageUrl(url: string): string {
  const u = url.trim();
  if (!u.startsWith("https://") || u.length > LIMITS.imageUrl) {
    throw invalid("Image links must start with https:// and be under 2048 characters.");
  }
  return u;
}

export function validateVariant(v: VariantInput): VariantInput {
  const sku = v.sku.trim();
  if (!/^[A-Za-z0-9_-]{1,64}$/.test(sku)) throw invalid("SKU must be 1-64 characters: letters, digits, - or _.");
  validatePriceCents(v.price_cents);
  if (!Number.isInteger(v.stock_on_hand) || v.stock_on_hand < 0 || v.stock_on_hand > LIMITS.startingStock) {
    throw invalid("Starting stock must be a whole number between 0 and 1,000,000.");
  }
  return { sku, name: text("Variant name", v.name, LIMITS.variantName), price_cents: v.price_cents, stock_on_hand: v.stock_on_hand };
}

function checkDescription(d: string): string {
  if (count(d) > LIMITS.description) throw invalid(`Description must be at most ${LIMITS.description} characters.`);
  return d.trim();
}

export function validateCreateProduct(input: CreateProductInput): CreateProductInput {
  const name = text("Name", input.name, LIMITS.productName);
  const description = input.description === undefined ? "" : checkDescription(input.description);
  if (input.variants.length < 1 || input.variants.length > LIMITS.variants) {
    throw invalid(`A product needs between 1 and ${LIMITS.variants} variants.`);
  }
  const variants = input.variants.map(validateVariant);
  if (new Set(variants.map((v) => v.sku)).size !== variants.length) throw invalid("Two variants share the same SKU.");
  if (new Set(variants.map((v) => v.name)).size !== variants.length) throw invalid("Two variants share the same name.");
  const images = input.image_urls ?? [];
  if (images.length > LIMITS.images) throw invalid(`At most ${LIMITS.images} images per product.`);
  return {
    name,
    ...(description ? { description } : {}),
    ...(input.category_id ? { category_id: input.category_id } : {}),
    variants,
    image_urls: images.map(validateImageUrl),
  };
}

export function validateUpdateProduct(p: UpdateProductInput): UpdateProductInput {
  const out: UpdateProductInput = {};
  if (p.name !== undefined) out.name = text("Name", p.name, LIMITS.productName);
  if (p.description !== undefined) out.description = checkDescription(p.description);
  if (p.category_id !== undefined) out.category_id = p.category_id;
  if (p.is_active !== undefined) out.is_active = p.is_active;
  return out;
}

export function validateUpdateVariant(p: UpdateVariantInput): UpdateVariantInput {
  const out: UpdateVariantInput = {};
  if (p.name !== undefined) out.name = text("Variant name", p.name, LIMITS.variantName);
  if (p.price_cents !== undefined) {
    validatePriceCents(p.price_cents);
    out.price_cents = p.price_cents;
  }
  if (p.is_active !== undefined) out.is_active = p.is_active;
  return out;
}

export function validateStockAdjustment(a: StockAdjustment): StockAdjustment {
  const note = a.note.trim();
  if (count(note) < 1 || count(note) > LIMITS.note) throw invalid(`Add a note explaining the change (up to ${LIMITS.note} characters).`);
  if (!Number.isInteger(a.delta) || a.delta === 0 || Math.abs(a.delta) > LIMITS.stockDelta) {
    throw invalid("The change must be a whole number other than zero (at most 1,000,000).");
  }
  const directionOk = a.reason === "restock" || a.reason === "return" ? a.delta > 0 : a.reason === "damage" ? a.delta < 0 : true;
  if (!directionOk) throw invalid("Restock and return add stock, and damage removes it.");
  return { delta: a.delta, reason: a.reason, note };
}

// ---------- products ----------

export const listAdminProducts = async (params: ListProductsParams = {}, signal?: AbortSignal) =>
  api.get<Page<ProductSummary>>("/admin/products", { query: { ...params }, signal });

export const getAdminProduct = async (id: Uuid, signal?: AbortSignal) =>
  api.get<AdminProductDetail>(`/admin/products/${id}`, { signal });

export async function createProduct(input: CreateProductInput): Promise<AdminProductDetail> {
  return api.post<AdminProductDetail>("/admin/products", validateCreateProduct(input));
}

export async function updateProduct(id: Uuid, patch: UpdateProductInput): Promise<AdminProduct> {
  return api.patch<AdminProduct>(`/admin/products/${id}`, validateUpdateProduct(patch));
}

/** Hides the product from shoppers. Rows are never deleted: orders and carts refer to them. */
export async function deactivateProduct(id: Uuid): Promise<void> {
  await api.delete<void>(`/admin/products/${id}`);
}

export const reactivateProduct = (id: Uuid) => updateProduct(id, { is_active: true });

// ---------- variants and stock ----------

export async function addVariant(productId: Uuid, input: VariantInput): Promise<AdminVariant> {
  return api.post<AdminVariant>(`/admin/products/${productId}/variants`, validateVariant(input));
}

/** A price change affects new orders only; existing orders keep the price they were placed at. */
export async function updateVariant(id: Uuid, patch: UpdateVariantInput): Promise<AdminVariant> {
  return api.patch<AdminVariant>(`/admin/variants/${id}`, validateUpdateVariant(patch));
}

/**
 * Changes stock by an amount, never to an absolute number, and records who and why.
 * 409 = the new level would drop below units held by orders that are being paid for.
 */
export async function adjustStock(variantId: Uuid, adjustment: StockAdjustment): Promise<StockResult> {
  return api.post<StockResult>(`/admin/variants/${variantId}/stock`, validateStockAdjustment(adjustment));
}

// ---------- images (links only: uploads come later) ----------

export async function addImage(productId: Uuid, url: string): Promise<ProductImage> {
  return api.post<ProductImage>(`/admin/products/${productId}/images`, { url: validateImageUrl(url) });
}

export async function deleteImage(id: Uuid): Promise<void> {
  await api.delete<void>(`/admin/images/${id}`);
}

// ---------- categories ----------

export async function createCategory(input: CategoryInput): Promise<Category> {
  return api.post<Category>("/admin/categories", {
    name: text("Category name", input.name, LIMITS.categoryName),
    ...(input.parent_id ? { parent_id: input.parent_id } : {}),
  });
}

/** 422 if the move would put a category under itself or one of its own children. */
export async function updateCategory(id: Uuid, patch: { name?: string; parent_id?: Uuid }): Promise<Category> {
  return api.patch<Category>(`/admin/categories/${id}`, {
    ...(patch.name !== undefined ? { name: text("Category name", patch.name, LIMITS.categoryName) } : {}),
    ...(patch.parent_id ? { parent_id: patch.parent_id } : {}),
  });
}