-- Preserve WordPress profile and billing/shipping information without fabricated defaults.
-- Giữ thông tin hồ sơ, billing/shipping và cho phép dữ liệu nguồn chưa đầy đủ.
ALTER TABLE user_profiles
    ADD COLUMN nickname VARCHAR(250) NULL,
    ADD COLUMN user_nicename VARCHAR(200) NULL,
    ADD COLUMN salutation VARCHAR(30) NULL,
    ADD COLUMN company_industry VARCHAR(255) NULL;
ALTER TABLE user_addresses
    ADD COLUMN first_name VARCHAR(100) NULL,
    ADD COLUMN last_name VARCHAR(100) NULL,
    ADD COLUMN company_name VARCHAR(255) NULL,
    ADD COLUMN email VARCHAR(320) NULL,
    ADD COLUMN fax VARCHAR(100) NULL,
    ADD COLUMN address_line_2 VARCHAR(500) NULL,
    ADD COLUMN city VARCHAR(150) NULL,
    MODIFY COLUMN recipient_name VARCHAR(255) NULL,
    MODIFY COLUMN phone VARCHAR(40) NULL,
    MODIFY COLUMN address_line VARCHAR(500) NULL,
    MODIFY COLUMN province VARCHAR(150) NULL,
    MODIFY COLUMN country_code CHAR(2) NULL DEFAULT NULL;
