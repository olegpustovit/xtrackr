-- Sign-in is by email. Existing usernames are kept as-is until their owners set an email.
ALTER TABLE users RENAME COLUMN username TO email;
