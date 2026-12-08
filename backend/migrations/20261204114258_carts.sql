-- Add migration script here
CREATE TABLE carts (
    id         UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    token      UUID NOT NULL UNIQUE DEFAULT gen_random_uuid(),  -- guest handle
    user_id    UUID REFERENCES users(id) ON DELETE CASCADE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
-- At most one cart per user, any number of guest carts.
CREATE UNIQUE INDEX carts_user_idx ON carts(user_id) WHERE user_id IS NOT NULL;

CREATE TABLE cart_items (
    cart_id    UUID NOT NULL REFERENCES carts(id) ON DELETE CASCADE,
    variant_id UUID NOT NULL REFERENCES product_variants(id) ON DELETE CASCADE,
    quantity   INTEGER NOT NULL CHECK (quantity > 0),
    PRIMARY KEY (cart_id, variant_id)
);