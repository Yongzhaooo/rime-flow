-- Speech results in Rime's own candidate window, for the Windows voice frontend.
--
-- The frontend (voice/windows) owns the speech session: the trigger key, the core process, word
-- revision and the decision to commit or cancel. Rime only draws. The frontend writes what to show
-- into a small view file and presses F24 in the window it is speaking into; on F24 this processor
-- reads the file and puts it on screen, as the input text with its candidate menu, or commits it.
-- Weasel cannot be reached from outside any other way, and a key keeps the view in the input
-- context it belongs to.
--
-- The native reader opens only the current user's DPAPI-protected view. Its payload is UTF-8:
--   rime-flow-voice 1
--   ID            the session, a number
--   OP            show | commit | clear
--   CURSOR        highlighted candidate, 0-based, or -1
--   PREEDIT       the text shown in place of the input
--   CANDIDATE...  zero or more
--   end
--
-- Any other key while a view is shown ends it and then does its normal work: the frontend let the
-- key through because the user went on typing, and has already cancelled the session itself.
-- On a host without %LOCALAPPDATA% (Linux, Android) this does nothing, except on macOS, where
-- the agent of voice/macos answers over a socket through the native library: see `mac` below.
local M = {}

local kAccepted, kNoop = 1, 2
local F24 = 0xffd5
local PROPERTY = 'rime_flow_voice'
local root = os.getenv('LOCALAPPDATA')
local dir = root and (root .. '\\rime-flow\\voice\\')

local reader

function M.parse(data)
    local lines = {}
    for line in (data .. '\n'):gmatch('([^\n]*)\n') do lines[#lines + 1] = line:gsub('\r$', '') end
    while #lines > 0 and lines[#lines] == '' do lines[#lines] = nil end
    if lines[1] ~= 'rime-flow-voice 1' or lines[#lines] ~= 'end' or #lines < 6 then return nil end
    local id, op, cursor = lines[2], lines[3], tonumber(lines[4])
    if not id:match('^%d+$') or not cursor or not (op == 'show' or op == 'commit' or op == 'clear') then
        return nil
    end
    local candidates = {}
    for i = 6, #lines - 1 do candidates[#candidates + 1] = lines[i] end
    return { id = id, op = op, cursor = cursor, preedit = lines[5], candidates = candidates }
end

local function read_view()
    if reader == nil then
        reader = false
        if type(package.loadlib) == 'function' then
            local path = rime_api.get_user_data_dir() .. '/mixed-input/rime_mixed_input.dll'
            reader = package.loadlib(path, 'luaopen_rime_mixed_voice') or false
        end
    end
    local data = reader and reader()
    return data and M.parse(data)
end

local function acknowledge(id)
    local file = io.open(dir .. 'ack', 'wb')
    if file then
        file:write(id)
        file:close()
    end
end

local function hide(ctx)
    ctx:set_property(PROPERTY, '')
    ctx:clear()
end

local function rows(view, len)
    for _, text in ipairs(view.candidates) do
        local cand = Candidate('rime_flow_voice', 0, len, text, '')
        cand.preedit = view.preedit
        yield(cand)
    end
end

-- The input becomes the text to show, in one segment whose menu is the view's candidates. The
-- host composed the new input with every translator; that menu is replaced, as the Switcher does.
local function show(ctx, view)
    ctx:set_property(PROPERTY, view.id)
    if ctx.input ~= view.preedit then ctx.input = view.preedit end
    local segs = ctx.composition:toSegmentation()
    while not segs:empty() do segs:pop_back() end
    local seg = Segment(0, #view.preedit)
    seg.tags = Set({ PROPERTY })
    segs:add_segment(seg)
    seg = segs:back()
    seg.status = 'kGuess'
    local menu = Menu()
    menu:add_translation(Translation(rows, view, #view.preedit))
    seg.menu = menu
    seg.selected_index = math.max(view.cursor, 0)
end

-- macOS (Squirrel). Rime itself sees the trigger, right Option, and forwards it and the editing
-- keys to the agent, which runs the same session as the Windows frontend and answers each key
-- with a view. Unlike Weasel's view, the input stays empty: Squirrel commits the raw input when
-- the text box loses focus, and speech must then be dropped, not typed. A segment of no length
-- carries the menu, as Rime's own schema switcher does, so the host commits nothing.
local ALT_R = 0xffea
local NAMES = {
    [0xff1b] = 'Escape', [0xff51] = 'Left', [0xff52] = 'Up', [0xff53] = 'Right', [0xff54] = 'Down',
    [0xff50] = 'Home', [0xff57] = 'End', [0xff55] = 'PageUp', [0xff56] = 'PageDown',
    [0xff08] = 'Backspace', [0xffff] = 'Delete', [0x20] = 'Space', [0xff0d] = 'Enter',
    [0xff8d] = 'Enter',
}
local ask, held, quiet

local function agent()
    if ask == nil then
        ask = false
        if type(package.loadlib) == 'function' then
            local path = rime_api.get_user_data_dir() .. '/mixed-input/librime_mixed_input.dylib'
            local open = package.loadlib(path, 'luaopen_rime_mixed_voice')
            ask = open and open() or false
        end
    end
    return ask
end

function M.name(key)
    local code = key.keycode
    if code == ALT_R then return 'Trigger' end
    if code >= 0x30 and code <= 0x39 then return 'Digit' .. (code - 0x30) end
    return NAMES[code] or 'Other'
end

local function show_here(ctx, view)
    ctx:set_property(PROPERTY, view.id)
    if ctx.input ~= '' then
        quiet = true
        ctx:clear()
        quiet = false
    end
    local segs = ctx.composition:toSegmentation()
    while not segs:empty() do segs:pop_back() end
    local seg = Segment(0, 0)
    seg.tags = Set({ PROPERTY })
    -- With a menu the highlighted row's preedit is drawn; without one, the prompt.
    if #view.candidates == 0 then seg.prompt = view.preedit end
    segs:add_segment(seg)
    seg = segs:back()
    seg.status = 'kGuess'
    if #view.candidates > 0 then
        local menu = Menu()
        menu:add_translation(Translation(rows, view, 0))
        seg.menu = menu
        seg.selected_index = math.max(view.cursor, 0)
    end
end

local function apply(ctx, env, answer)
    local view = answer and M.parse(answer)
    local shown = ctx:get_property(PROPERTY)
    if not view then
        if shown ~= '' then hide(ctx) end
    elseif view.op == 'show' then
        show_here(ctx, view)
    elseif view.op == 'commit' then
        hide(ctx)
        if shown == view.id then env.engine:commit_text(view.preedit) end
    elseif shown ~= '' then
        hide(ctx)
    end
    return kAccepted
end

local function mac(key, env)
    local talk = agent()
    if not talk then return kNoop end
    local ctx = env.engine.context
    local shown = ctx:get_property(PROPERTY) ~= ''
    if key.keycode == ALT_R then
        if key:release() then
            if not held then return kNoop end
            held = false
            return apply(ctx, env, talk('key\tTrigger\t0'))
        end
        -- Pinyin being typed keeps the key, and so does Option held with other modifiers.
        if (ctx:is_composing() and not shown) or key:ctrl() or key:shift() or key:super() then
            return kNoop
        end
        local answer = talk('key\tTrigger\t1')
        if not answer then return kNoop end -- no agent: Option does what it always does
        held = true
        return apply(ctx, env, answer)
    end
    if not shown and not held then return kNoop end
    -- A modifier alone is kept from Rime, as on Windows: a Shift tap would switch to ASCII.
    if key.keycode >= 0xffe1 and key.keycode <= 0xffee then return kAccepted end
    if key:release() then return kNoop end
    local answer = talk('key\t' .. M.name(key) .. '\t1')
    if answer == 'pass\n' or not answer then
        if shown then hide(ctx) end
        return kNoop -- the user went on typing; the agent has dropped the session
    end
    return apply(ctx, env, answer)
end

-- The host cleared the input context (focus moved, the app went away): tell the agent.
local function cleared(ctx)
    if quiet or ctx:get_property(PROPERTY) == '' or ctx:is_composing() then return end
    ctx:set_property(PROPERTY, '')
    held = false
    if ask then ask('focus') end
end

function M.func(key, env)
    if not dir then return mac(key, env) end
    local ctx = env.engine.context
    if key.keycode == F24 then -- with whatever modifiers the user holds at that moment
        if key:release() then return kAccepted end
        local view = read_view()
        if not view then return kAccepted end
        local shown = ctx:get_property(PROPERTY)
        if view.op == 'show' then
            show(ctx, view)
            acknowledge(view.id)
        elseif view.op == 'commit' and shown == view.id then
            -- Only once, and only where this session is on screen.
            hide(ctx)
            env.engine:commit_text(view.preedit)
        elseif view.op == 'clear' and shown ~= '' then
            hide(ctx)
        end
        return kAccepted
    end
    if ctx:get_property(PROPERTY) == '' then return kNoop end
    if key.keycode >= 0xffe1 and key.keycode <= 0xffee then
        -- A modifier alone is kept from Rime: a Shift tap would switch to ASCII and commit
        -- the shown text as typed input.
        return kAccepted
    end
    if not key:release() then hide(ctx) end
    return kNoop
end

-- Runs ahead of `processor`, the one this is chained in front of.
function M.wrap(processor)
    return {
        init = function(env)
            if processor.init then processor.init(env) end
            if not dir and agent() then
                env.voice_update = env.engine.context.update_notifier:connect(cleared)
            end
        end,
        fini = function(env)
            if env.voice_update then env.voice_update:disconnect() end
            if processor.fini then processor.fini(env) end
        end,
        func = function(key, env)
            local result = M.func(key, env)
            if result ~= kNoop then return result end
            return processor.func(key, env)
        end,
    }
end

return M
