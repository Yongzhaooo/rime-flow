-- Run with Lua 5.4 from the project root. The model and the Rime host are stubbed.
rime_api = {
    get_user_data_dir = function() return 'dummy' end,
    get_shared_data_dir = function() return 'dummy' end,
}
io.open = function(path)
    if path:find('sentence.model', 1, true) then return { close = function() end } end
end
-- The stub model gives each later sentence a higher score, which reverses their order.
package.loadlib = function()
    return function()
        return function(text)
            local out = {}
            for _ in text:gmatch('[^\n]+') do out[#out + 1] = tostring(#out) end
            return table.concat(out, '\n')
        end
    end
end
yield = coroutine.yield
local rank = dofile('lua/mixed_rank.lua')

local function cand(text, kind, stop)
    local c = { text = text, type = kind, _end = stop or 4 }
    function c:get_genuine() return self end
    function c:to_phrase() return { weight = 0 } end
    return c
end

local function check(name, list, want)
    local config = {
        get_int = function() return 5 end,
        get_list_size = function() return 0 end,
    }
    local env = { engine = { schema = { config = config },
                             context = { get_option = function() return false end } } }
    local layer = rank.wrap({ func = function(input) for _, c in ipairs(input) do yield(c) end end })
    layer.init(env)
    assert(env.rank, 'the sentence layer is off')
    local got = {}
    for c in coroutine.wrap(function() layer.func(list, env) end) do got[#got + 1] = c.text end
    got = table.concat(got, ' ')
    assert(got == want, ('%s\n  got:  %s\n  want: %s'):format(name, got, want))
end

-- The collecting loop reads these to the end.
check('no candidates', {}, '')
check('one sentence', { cand('甲', 'sentence') }, '甲')
check('sentences only', { cand('甲', 'sentence'), cand('乙', 'sentence') }, '乙 甲')
-- The collecting loop stops early, and the rest must still come through.
check('a shorter candidate follows',
      { cand('甲', 'sentence'), cand('乙', 'sentence'), cand('丙', 'phrase', 2), cand('丁', 'phrase', 2) },
      '乙 甲 丙 丁')
check('a shorter candidate is last', { cand('甲', 'sentence'), cand('丙', 'phrase', 2) }, '甲 丙')
check('a whole word leads', { cand('甲', 'phrase'), cand('乙', 'phrase'), cand('丙', 'phrase', 2) }, '甲 乙 丙')
check('a whole word alone', { cand('甲', 'phrase') }, '甲')
local many, names = {}, {}
for i = 1, 16 do
    names[i] = 'w' .. i
    many[i] = cand(names[i], i == 1 and 'sentence' or 'phrase')
end
check('more rows than are looked at', many, table.concat(names, ' '))
print('rank: every candidate passes once, and a finished source is not resumed')
