-- A server's files as `adroit://<environment>/<path>` buffers: read and
-- written through the window, which asks the server's file API. Each write
-- carries the version the buffer was read at, so a file an agent wrote in
-- the meantime is shown beside the buffer as a diff rather than overwritten.
local M = {}

local chan

local function set_text(buf, text)
  local lines = vim.split(text, "\n", { plain = true })
  local eol = #lines > 1 and lines[#lines] == ""
  if eol then
    table.remove(lines)
  end
  vim.api.nvim_buf_set_lines(buf, 0, -1, false, lines)
  vim.bo[buf].eol = eol
  vim.bo[buf].fixeol = eol
end

local function text_of(buf)
  local lines = vim.api.nvim_buf_get_lines(buf, 0, -1, false)
  local text = table.concat(lines, "\n")
  if vim.bo[buf].eol and not (#lines == 1 and lines[1] == "") then
    text = text .. "\n"
  end
  return text
end

local function path_of(name)
  return name:match("^adroit://[^/]+(/.*)$")
end

local function warn(text)
  vim.notify("adroit: " .. text, vim.log.levels.WARN)
end

function M.read(buf, name)
  -- A swap file is kept on this machine and names the server's file only
  -- by its buffer, so two editors of one file would stop at each other's.
  vim.bo[buf].swapfile = false
  local ok, got = pcall(vim.rpcrequest, chan, "adroit_file_read", name)
  if not ok then
    vim.notify("adroit: cannot read " .. name .. ": " .. tostring(got), vim.log.levels.ERROR)
    return
  end
  set_text(buf, got.contents)
  vim.b[buf].adroit_version = got.version
  vim.b[buf].adroit_conflict = nil
  vim.bo[buf].buftype = "acwrite"
  vim.bo[buf].modified = false
  local filetype = vim.filetype.match({ buf = buf, filename = path_of(name) })
  if filetype then
    vim.bo[buf].filetype = filetype
  end
end

-- Shows what the server holds now beside the buffer, as a diff.
local function conflict(buf, name, current)
  vim.b[buf].adroit_conflict = current.version or vim.NIL
  local win = vim.fn.bufwinid(buf)
  if win ~= -1 then
    vim.api.nvim_set_current_win(win)
  end
  vim.cmd("diffthis")
  vim.cmd("vertical new")
  local theirs = vim.api.nvim_get_current_buf()
  vim.bo[theirs].buftype = "nofile"
  vim.bo[theirs].bufhidden = "wipe"
  vim.bo[theirs].swapfile = false
  pcall(vim.api.nvim_buf_set_name, theirs, name .. " (on the server)")
  set_text(theirs, current.contents or "")
  vim.bo[theirs].modifiable = false
  vim.bo[theirs].filetype = vim.bo[buf].filetype
  vim.cmd("diffthis")
  warn(name .. " changed on the server since it was read; :w! writes over it")
end

function M.write(buf, name, force)
  local expected = vim.b[buf].adroit_version
  if force and vim.b[buf].adroit_conflict ~= nil then
    expected = vim.b[buf].adroit_conflict
  end
  local ok, got = pcall(vim.rpcrequest, chan, "adroit_file_write", name, text_of(buf), expected or vim.NIL)
  if not ok then
    vim.notify("adroit: cannot write " .. name .. ": " .. tostring(got), vim.log.levels.ERROR)
    return
  end
  if got.written then
    vim.b[buf].adroit_version = got.written
    vim.b[buf].adroit_conflict = nil
    vim.bo[buf].modified = false
  else
    -- Shown once the write is over, which would put the windows back.
    vim.schedule(function()
      conflict(buf, name, got.conflict)
    end)
  end
end

-- The server says `name` changed: a buffer with no changes of its own reads
-- it again, one with changes is warned.
function M.changed(name)
  local buf = vim.fn.bufnr(name)
  if buf == -1 or not vim.api.nvim_buf_is_loaded(buf) then
    return
  end
  if vim.bo[buf].modified then
    warn(name .. " changed on the server; :e! reads it again, dropping your changes")
  else
    M.read(buf, name)
  end
end

-- `:Grep pattern [root]` asks the server's search, under the folder of the
-- current buffer's file unless a root is named, into the quickfix list.
local function grep(opts)
  local name = vim.api.nvim_buf_get_name(0)
  local environment, path = name:match("^adroit://([^/]+)(/.*)$")
  if not environment then
    warn(":Grep searches the server of an adroit:// buffer")
    return
  end
  local pattern, root = opts.fargs[1], opts.fargs[2] or vim.fs.dirname(path)
  local ok, hits = pcall(vim.rpcrequest, chan, "adroit_file_search", environment, root, pattern)
  if not ok then
    vim.notify("adroit: cannot search: " .. tostring(hits), vim.log.levels.ERROR)
    return
  end
  vim.fn.setqflist({}, " ", { title = "Grep " .. pattern, items = hits })
  if #hits > 0 then
    vim.cmd("copen")
  else
    warn("nothing found")
  end
end

function M.setup(channel)
  chan = channel
  local group = vim.api.nvim_create_augroup("adroit_files", { clear = true })
  vim.api.nvim_create_autocmd("BufReadCmd", {
    group = group,
    pattern = "adroit://*",
    callback = function(ev)
      M.read(ev.buf, ev.match)
    end,
  })
  vim.api.nvim_create_autocmd("BufWriteCmd", {
    group = group,
    pattern = "adroit://*",
    callback = function(ev)
      M.write(ev.buf, ev.match, vim.v.cmdbang == 1)
    end,
  })
  vim.api.nvim_create_user_command("Grep", grep, { nargs = "+" })
  vim.cmd([[cnoreabbrev <expr> grep (getcmdtype() ==# ':' && getcmdline() ==# 'grep') ? 'Grep' : 'grep']])
end

return M
