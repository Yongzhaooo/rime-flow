-- Drive the real commit handlers and filesystem, without loading a host or a native plugin.
local root, mode = arg[1], arg[2]
rime_api = { get_user_data_dir = function() return root end }
package.loadlib = function() return function() return function() end end end
Component = { Translator = function() return {} end }
local config = {
    get_list_size = function() return 0 end,
    get_string = function() end,
    get_int = function() end,
    get_bool = function(_, name)
        if name == 'mixed_input/recent' then return true end
        if mode == 'off' then return false end
        if name == 'mixed_input/' .. mode then return true end
    end,
}
local callback, property
local ctx = {
    input = 'qivoraba',
    composition = { toSegmentation = function() return { get_segments = function() return {} end } end },
    get_selected_candidate = function() return { type = 'mixed_input', text = 'Qivora 吧' } end,
    get_option = function() return false end,
    get_property = function() return property or '' end,
    set_property = function(_, _, value) property = value end,
    commit_notifier = { connect = function(_, fn)
        callback = fn
        return { disconnect = function() end }
    end },
}
local engine = { schema = { config = config }, context = ctx }
local split, env = dofile('lua/mixed_split.lua'), { engine = engine }
split.init(env)
env.offer = { typed = ctx.input, { text = 'Qivora 吧', words = { 'Qivora' } } }
callback(ctx)
split.fini(env)

local recent, filter = dofile('lua/mixed_recent.lua'), { engine = engine }
recent.init(filter)
recent.confirmed(ctx, {}, { { code = 'yunling', text = '云翎' } })
assert(filter.settings.store.recent.yunling[1].text == '云翎')
recent.fini(filter)
