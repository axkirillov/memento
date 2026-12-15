local api = vim.api
local channel = api.nvim_list_uis()[1].chan
local attached = {}

vim.o.swapfile = false
vim.o.hidden = true
vim.o.more = false
vim.o.clipboard = 'unnamedplus'
vim.opt.shortmess:append('F')

local function is_file(buffer)
  return api.nvim_buf_is_valid(buffer) and vim.bo[buffer].buftype == ''
end

local function send_text(buffer)
  vim.rpcnotify(channel, 'memento_buffer', buffer, api.nvim_buf_get_lines(buffer, 0, -1, false))
end

local function send_cursor()
  local buffer = api.nvim_get_current_buf()
  if not is_file(buffer) then
    return
  end
  local cursor = api.nvim_win_get_cursor(0)
  local visual = vim.fn.getpos('v')
  vim.rpcnotify(
    channel,
    'memento_cursor',
    buffer,
    cursor[1] - 1,
    cursor[2],
    api.nvim_get_mode().mode,
    visual[2] - 1,
    visual[3] - 1,
    vim.bo[buffer].modified
  )
end

local function watch(buffer)
  if not is_file(buffer) then
    return
  end
  send_text(buffer)
  if not attached[buffer] then
    attached[buffer] = api.nvim_buf_attach(buffer, false, {
      on_lines = function(_, changed, _, first, last, new_last)
        vim.rpcnotify(
          channel,
          'memento_lines',
          changed,
          first,
          last,
          api.nvim_buf_get_lines(changed, first, new_last, false)
        )
      end,
      on_reload = function(_, reloaded)
        send_text(reloaded)
      end,
      on_detach = function(_, detached)
        attached[detached] = nil
      end,
    })
  end
  send_cursor()
end

local group = api.nvim_create_augroup('memento', {})

api.nvim_create_autocmd({ 'BufEnter', 'BufReadPost' }, {
  group = group,
  callback = function(event)
    if event.buf == api.nvim_get_current_buf() then
      watch(event.buf)
    end
  end,
})

api.nvim_create_autocmd({
  'CursorMoved',
  'CursorMovedI',
  'ModeChanged',
  'BufModifiedSet',
  'BufWritePost',
  'TextChanged',
  'TextChangedI',
}, {
  group = group,
  callback = function()
    send_cursor()
  end,
})

local function leave_visual()
  if api.nvim_get_mode().mode:find('^[vVsS\22\19]') then
    vim.cmd('normal! \27')
  end
end

local function is_normal()
  return api.nvim_get_mode().mode:sub(1, 1) == 'n'
end

memento = {}

function memento.open(serial, path)
  local opened, problem = pcall(vim.cmd.edit, vim.fn.fnameescape(path))
  vim.rpcnotify(channel, 'memento_opened', serial)
  if opened then
    watch(api.nvim_get_current_buf())
  else
    api.nvim_echo({ { tostring(problem) } }, true, { err = true })
  end
end

function memento.click(line, column, clicks)
  leave_visual()
  pcall(api.nvim_win_set_cursor, 0, { line + 1, column })
  if is_normal() and clicks == 2 then
    vim.cmd('normal! viw')
  elseif is_normal() and clicks > 2 then
    vim.cmd('normal! V')
  end
  send_cursor()
end

function memento.drag(anchor_line, anchor_column, line, column)
  if is_normal() then
    pcall(api.nvim_win_set_cursor, 0, { anchor_line + 1, anchor_column })
    vim.cmd('normal! v')
  end
  pcall(api.nvim_win_set_cursor, 0, { line + 1, column })
  send_cursor()
end
