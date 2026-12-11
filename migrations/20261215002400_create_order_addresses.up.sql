-- Immutable billing/shipping snapshots.
CREATE TABLE order_addresses (
 id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT, order_id BIGINT UNSIGNED NOT NULL, address_type VARCHAR(20) NOT NULL,
 first_name VARCHAR(100) NULL, last_name VARCHAR(100) NULL, recipient_name VARCHAR(255) NULL, company_name VARCHAR(255) NULL,
 email VARCHAR(320) NULL, phone VARCHAR(40) NULL, address_line VARCHAR(500) NULL, address_line_2 VARCHAR(500) NULL,
 ward VARCHAR(150) NULL, district VARCHAR(150) NULL, city VARCHAR(150) NULL, province VARCHAR(150) NULL, country_code CHAR(2) NULL, postal_code VARCHAR(30) NULL,
 PRIMARY KEY(id), UNIQUE KEY uq_order_addresses_type(order_id,address_type),
 CONSTRAINT fk_order_addresses_order FOREIGN KEY(order_id) REFERENCES orders(id) ON DELETE RESTRICT,
 CONSTRAINT chk_order_addresses_type CHECK(address_type IN ('billing','shipping'))
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;