-- Restoring strict nullability fails if imported addresses are incomplete; never replace missing values.
-- Khôi phục NOT NULL sẽ thất bại nếu địa chỉ thiếu dữ liệu; không tự bịa giá trị.
ALTER TABLE user_addresses
    MODIFY COLUMN recipient_name VARCHAR(255) NOT NULL,
    MODIFY COLUMN phone VARCHAR(40) NOT NULL,
    MODIFY COLUMN address_line VARCHAR(500) NOT NULL,
    MODIFY COLUMN province VARCHAR(150) NOT NULL,
    MODIFY COLUMN country_code CHAR(2) NOT NULL DEFAULT 'VN',
    DROP COLUMN first_name, DROP COLUMN last_name, DROP COLUMN company_name,
    DROP COLUMN email, DROP COLUMN fax, DROP COLUMN address_line_2, DROP COLUMN city;
ALTER TABLE user_profiles
    DROP COLUMN nickname, DROP COLUMN user_nicename,
    DROP COLUMN salutation, DROP COLUMN company_industry;
