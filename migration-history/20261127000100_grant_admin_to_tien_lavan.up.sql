-- Grant Administrator role to the initial ForgeRust administrator.
-- Cấp quyền quản trị cho tài khoản quản trị ban đầu.

INSERT INTO user_roles (user_id, role_id)
SELECT u.id, r.id
FROM users AS u
CROSS JOIN roles AS r
WHERE u.username = 'tien.lavan'
  AND r.role_key = 'admin'
  AND NOT EXISTS (
      SELECT 1
      FROM user_roles AS ur
      WHERE ur.user_id = u.id
        AND ur.role_id = r.id
  );