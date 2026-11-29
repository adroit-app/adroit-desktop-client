-- What adroit suggests for the editor of servers' files. It runs before the
-- user's configuration, which may change any of it.
local o = vim.o
-- The window tells of what is written itself.
o.shortmess = o.shortmess .. "I"
-- A buffer of a server's file is read again when the server says it
-- changed, not when focus comes back.
o.autoread = false
