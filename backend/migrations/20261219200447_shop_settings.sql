CREATE TABLE shop_settings (
    id                            BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK (id), -- one row only
    shop_name                     TEXT   NOT NULL DEFAULT 'My Shop',
    reservation_ttl_minutes       INTEGER NOT NULL DEFAULT 3 CHECK (reservation_ttl_minutes BETWEEN 1 AND 30),
    min_order_cents               BIGINT NOT NULL DEFAULT 0 CHECK (min_order_cents >= 0 AND min_order_cents % 100 = 0),
    delivery_fee_cents            BIGINT NOT NULL DEFAULT 0 CHECK (delivery_fee_cents >= 0 AND delivery_fee_cents % 100 = 0),
    free_delivery_threshold_cents BIGINT CHECK (free_delivery_threshold_cents > 0 AND free_delivery_threshold_cents % 100 = 0)
);
INSERT INTO shop_settings DEFAULT VALUES;