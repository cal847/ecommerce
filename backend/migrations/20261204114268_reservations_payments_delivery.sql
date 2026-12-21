-- Add migration script here
CREATE TYPE reservation_status AS ENUM ('active', 'consumed', 'released');

CREATE TABLE stock_reservations (
    id         UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    order_id   UUID NOT NULL REFERENCES orders(id) ON DELETE CASCADE,
    variant_id UUID NOT NULL REFERENCES product_variants(id),
    quantity   INTEGER NOT NULL CHECK (quantity > 0),
    status     reservation_status NOT NULL DEFAULT 'active',
    expires_at TIMESTAMPTZ NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX reservations_active_variant_idx ON stock_reservations(variant_id) WHERE status = 'active';
CREATE INDEX reservations_expiry_idx ON stock_reservations(expires_at) WHERE status = 'active';

CREATE TYPE payment_status AS ENUM ('pending', 'succeeded', 'failed', 'cancelled', 'timed_out');

CREATE TABLE payments (
    id                  UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    order_id            UUID NOT NULL REFERENCES orders(id),
    status              payment_status NOT NULL DEFAULT 'pending',
    phone               TEXT NOT NULL,
    amount_cents        BIGINT NOT NULL CHECK (amount_cents > 0),
    merchant_request_id TEXT,
    checkout_request_id TEXT UNIQUE,
    mpesa_receipt       TEXT UNIQUE,
    result_code         INTEGER,
    result_desc         TEXT,
    raw_callback        JSONB,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX payments_order_idx ON payments(order_id);
CREATE INDEX payments_pending_idx ON payments(created_at) WHERE status = 'pending';
CREATE UNIQUE INDEX payments_one_pending_per_order ON payments(order_id) WHERE status = 'pending';

CREATE TYPE delivery_status AS ENUM ('unassigned', 'assigned', 'picked_up', 'delivered', 'failed');

CREATE TABLE deliveries (
    id           UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    order_id     UUID NOT NULL UNIQUE REFERENCES orders(id) ON DELETE CASCADE,
    rider_id     UUID REFERENCES users(id) ON DELETE SET NULL,  -- must have role 'rider' (enforced in code)
    status       delivery_status NOT NULL DEFAULT 'unassigned',
    assigned_at  TIMESTAMPTZ,
    delivered_at TIMESTAMPTZ,
    notes        TEXT,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX deliveries_rider_idx ON deliveries(rider_id, status);

CREATE TABLE settings (
    key   TEXT PRIMARY KEY,
    value JSONB NOT NULL
);
INSERT INTO settings (key, value) VALUES
    ('delivery_fee_cents', '20000'),          -- flat KES 200
    ('reservation_ttl_minutes', '15');