/* Lua's own linit.c, replaced as its header suggests: the standard libraries plus the
 * mixed-input plugin.
 *
 * iOS does not let an app load code that is not part of it, so the prebuilt Lua has no working
 * package.loadlib. The plugin is linked into the app instead and found here under the file name
 * the Lua scripts already ask for. Every other name is refused, as before. */
#include <string.h>

#include "lauxlib.h"
#include "lua.h"
#include "lualib.h"

#define PLUGIN "librime_mixed_input.so"

int luaopen_rime_mixed_input(lua_State *L);
int luaopen_rime_mixed_rank(lua_State *L);
int luaopen_rime_mixed_split(lua_State *L);

static const luaL_Reg standard[] = {
    {LUA_GNAME, luaopen_base},
    {LUA_LOADLIBNAME, luaopen_package},
    {LUA_COLIBNAME, luaopen_coroutine},
    {LUA_TABLIBNAME, luaopen_table},
    {LUA_IOLIBNAME, luaopen_io},
    {LUA_OSLIBNAME, luaopen_os},
    {LUA_STRLIBNAME, luaopen_string},
    {LUA_MATHLIBNAME, luaopen_math},
    {LUA_UTF8LIBNAME, luaopen_utf8},
    {LUA_DBLIBNAME, luaopen_debug},
    {NULL, NULL}};

static const luaL_Reg plugin[] = {
    {"luaopen_rime_mixed_input", luaopen_rime_mixed_input},
    {"luaopen_rime_mixed_rank", luaopen_rime_mixed_rank},
    {"luaopen_rime_mixed_split", luaopen_rime_mixed_split},
    {NULL, NULL}};

static int loadlib(lua_State *L) {
    const char *path = luaL_checkstring(L, 1);
    const char *name = luaL_checkstring(L, 2);
    if (strcmp(path, PLUGIN) == 0) {
        for (const luaL_Reg *f = plugin; f->func; f++) {
            if (strcmp(name, f->name) == 0) {
                lua_pushcfunction(L, f->func);
                return 1;
            }
        }
    }
    luaL_pushfail(L);
    lua_pushliteral(L, "only the built-in plugin can be loaded");
    lua_pushliteral(L, "absent");
    return 3;
}

LUALIB_API void luaL_openlibs(lua_State *L) {
    for (const luaL_Reg *lib = standard; lib->func; lib++) {
        luaL_requiref(L, lib->name, lib->func, 1);
        lua_pop(L, 1);
    }
    lua_getglobal(L, LUA_LOADLIBNAME);
    lua_pushcfunction(L, loadlib);
    lua_setfield(L, -2, "loadlib");
    lua_pop(L, 1);
}
