-- The origin of an account: the name of the link of the public site that brought the person. NULL
-- means not known, which is normal. The flow of a sign-in with a provider keeps it until the
-- callback. The cleanup erases it from a user 14 months after the creation of the account.
ALTER TABLE users ADD COLUMN sign_up_source text CHECK (char_length(sign_up_source) <= 64);
ALTER TABLE sign_in_flows ADD COLUMN sign_up_source text CHECK (char_length(sign_up_source) <= 64);
