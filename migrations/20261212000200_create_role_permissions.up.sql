-- Webshop role-to-permission assignments.
-- Liên kết role với permission của Webshop.

CREATE TABLE role_permissions (
    role_id BIGINT UNSIGNED NOT NULL,
    permission_id BIGINT UNSIGNED NOT NULL,
    created_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
    PRIMARY KEY (role_id, permission_id),
    KEY idx_role_permissions_permission (permission_id),
    CONSTRAINT fk_role_permissions_role FOREIGN KEY (role_id) REFERENCES roles(id) ON DELETE CASCADE,
    CONSTRAINT fk_role_permissions_permission FOREIGN KEY (permission_id) REFERENCES permissions(id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

INSERT INTO permissions (permission_key, name, description) VALUES
 ('products.view','View products','Read product catalog'),
 ('products.create','Create products','Create products'),
 ('products.update','Update products','Update products'),
 ('products.delete','Delete products','Delete products'),
 ('orders.view','View orders','Read orders'),
 ('orders.manage','Manage orders','Manage order lifecycle'),
 ('customers.manage','Manage customers','Manage customer records'),
 ('inventory.manage','Manage inventory','Manage stock and movements'),
 ('cms.articles.manage','Manage articles','Manage CMS articles'),
 ('cms.pages.manage','Manage pages','Manage CMS pages'),
 ('media.manage','Manage media','Manage media files'),
 ('seo.manage','Manage SEO','Manage SEO metadata and URLs'),
 ('marketing.manage','Manage marketing','Manage coupons and promotions')
ON DUPLICATE KEY UPDATE permission_key=VALUES(permission_key);

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id FROM roles r CROSS JOIN permissions p
WHERE r.role_key='admin'
ON DUPLICATE KEY UPDATE role_id=VALUES(role_id);
