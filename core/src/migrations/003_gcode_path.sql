-- 使用者勾選「連同 G-code 下載」時,本體存於 blobs/,此處記相對路徑。NULL 代表未下載。
ALTER TABLE files ADD COLUMN gcode_path TEXT;
