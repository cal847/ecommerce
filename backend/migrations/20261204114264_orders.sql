-- Add migration script here
CREATE TYPE order_status AS ENUM (
    'pending_payment', 'paid', 'processing',
    'out_for_delivery', 'delivered', 'cancelled'
);

CREATE SEQUENCE order_number_seq START 1000;

CREATE TABLE orders (
    id                 UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    order_number       BIGINT NOT NULL UNIQUE DEFAULT nextval('order_number_seq'),
    public_token       UUID NOT NULL UNIQUE DEFAULT gen_random_uuid(),  -- guest lookup
    user_id            UUID REFERENCES users(id) ON DELETE SET NULL,    -- NULL = guest
    status             order_status NOT NULL DEFAULT 'pending_payment',
    customer_name      TEXT NOT NULL,
    customer_phone     TEXT NOT NULL,
    delivery_address   TEXT NOT NULL,
    delivery_notes     TEXT,
    subtotal_cents     BIGINT NOT NULL CHECK (subtotal_cents >= 0),
    delivery_fee_cents BIGINT NOT NULL CHECK (delivery_fee_cents >= 0),
    total_cents        BIGINT NOT NULL CHECK (total_cents = subtotal_cents + delivery_fee_cents),
    created_at         TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at         TIMESTAMPTZ NOT NULL DEFAULT now()
    idempotency_scope  TEXT,   
    idempotency_key  TEXT,   
);
CREATE INDEX orders_user_idx ON orders(user_id);
CREATE INDEX orders_status_idx ON orders(status, created_at);
CREATE UNIQUE INDEX orders_idempotency_idx
    ON orders (idempotency_scope, idempotency_key) WHERE idempotency_key IS NOT NULL;
    
-- Snapshots: later price/name changes must not rewrite history.
CREATE TABLE order_items (
    id               UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    order_id         UUID NOT NULL REFERENCES orders(id) ON DELETE CASCADE,
    variant_id       UUID REFERENCES product_variants(id) ON DELETE SET NULL,
    product_name     TEXT NOT NULL,
    variant_name     TEXT NOT NULL,
    sku              TEXT NOT NULL,
    unit_price_cents BIGINT NOT NULL CHECK (unit_price_cents >= 0),
    quantity         INTEGER NOT NULL CHECK (quantity > 0)
);
CREATE INDEX order_items_order_idx ON order_items(order_id);

CREATE TABLE order_status_history (
    id          UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    order_id    UUID NOT NULL REFERENCES orders(id) ON DELETE CASCADE,
    from_status order_status,
    to_status   order_status NOT NULL,
    changed_by  UUID REFERENCES users(id) ON DELETE SET NULL,  -- NULL = system
    note        TEXT,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX order_history_order_idx ON order_status_history(order_id, created_at);
