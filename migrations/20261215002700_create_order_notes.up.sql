-- Historical order notes.
CREATE TABLE order_notes (
 id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT, order_id BIGINT UNSIGNED NOT NULL, author_id BIGINT UNSIGNED NULL,
 author_name VARCHAR(255) NULL, content LONGTEXT NOT NULL, is_customer_visible BOOLEAN NOT NULL DEFAULT FALSE, created_at DATETIME(6) NOT NULL,
 PRIMARY KEY(id), KEY idx_order_notes_order(order_id,created_at),
 CONSTRAINT fk_order_notes_order FOREIGN KEY(order_id) REFERENCES orders(id) ON DELETE RESTRICT,
 CONSTRAINT fk_order_notes_author FOREIGN KEY(author_id) REFERENCES users(id) ON DELETE SET NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;