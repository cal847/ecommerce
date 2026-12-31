CREATE TYPE mpesa_kind AS ENUM ('paybill', 'till');

ALTER TABLE shop_settings
    ADD COLUMN mpesa_kind        mpesa_kind NOT NULL DEFAULT 'paybill',
    ADD COLUMN mpesa_shortcode   TEXT CHECK (mpesa_shortcode ~ '^[0-9]{5,7}$'),
    ADD COLUMN mpesa_till_number TEXT CHECK (mpesa_till_number ~ '^[0-9]{5,7}$'),
    ADD CONSTRAINT mpesa_till_needs_number CHECK (mpesa_kind <> 'till' OR mpesa_till_number IS NOT NULL);

-- A payment remembers the account it was started with, so a settings change mid-flight can't break it.
-- shortcode is NOT NULL with no default: fine because no payments exist yet.
ALTER TABLE payments
    ADD COLUMN kind          mpesa_kind NOT NULL DEFAULT 'paybill',
    ADD COLUMN shortcode     TEXT NOT NULL,
    ADD COLUMN till_number   TEXT,
    ADD COLUMN needs_review  BOOLEAN NOT NULL DEFAULT FALSE,
    ADD COLUMN review_reason TEXT;

CREATE INDEX payments_review_idx       ON payments(created_at) WHERE needs_review;
CREATE INDEX payments_phone_recent_idx ON payments(phone, created_at);