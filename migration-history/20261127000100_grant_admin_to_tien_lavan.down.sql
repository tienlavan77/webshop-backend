-- Revoke only the Administrator role granted to this account.
-- Chỉ thu hồi quyền Administrator của tài khoản này.

DELETE ur
FROM user_roles AS ur
INNER JOIN users AS u ON u.id = ur.user_id
INNER JOIN roles AS r ON r.id = ur.role_id
WHERE u.username = 'tien.lavan'
  AND r.role_key = 'admin';