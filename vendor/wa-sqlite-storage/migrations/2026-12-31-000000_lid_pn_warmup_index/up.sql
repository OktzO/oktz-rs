-- Bounded startup warm-up reads the newest rows for one device:
-- WHERE device_id = ? ORDER BY updated_at DESC, lid DESC LIMIT ?.
-- The base table's indexes lead with lid/phone_number, so without this
-- SQLite scans and sorts every row of the device before applying LIMIT.
CREATE INDEX idx_lid_pn_mapping_device_warmup
    ON lid_pn_mapping(device_id, updated_at DESC, lid DESC);
