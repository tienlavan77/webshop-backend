-- Reset password hash for the initial administrator.
-- Cập nhật password hash cho tài khoản quản trị ban đầu.

UPDATE users
SET password_hash = '$argon2id$v=19$m=19456,t=2,p=1$Fu7FS3mZFw1olF2jwrJSSg$xc5OSdW027xuhbFQ0yEw96uE9kEI1K1JIX8MsNnWv4c'
WHERE id = 43
  AND username = 'tien.lavan';