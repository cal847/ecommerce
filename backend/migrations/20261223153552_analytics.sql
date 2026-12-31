ALTER TABLE shop_settings
    ADD COLUMN low_stock_threshold INTEGER NOT NULL DEFAULT 5
        CHECK (low_stock_threshold BETWEEN 0 AND 100000);

-- Revenue queries scan paid transitions by time; status counts scan orders by time.
CREATE INDEX order_history_paid_idx ON order_status_history (created_at) WHERE to_status = 'paid';
CREATE INDEX orders_created_idx ON orders (created_at);