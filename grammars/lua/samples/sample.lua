--[[
Sample Lua module covering require, local/global functions,
long strings, tables, loops, and conditional blocks.
]]
local json = require("json")
local config = require("config")

local DEFAULT_HOST = "127.0.0.1"
local DEFAULT_PORT = 8080
local BANNER = [[
AutoParser Lua Pack
Ready for Tier A symbols
]]

local M = {
    host = DEFAULT_HOST,
    port = DEFAULT_PORT,
    enabled = true,
}

local function format_addr(host, port)
    return host .. ":" .. tostring(port)
end

local function clamp_value(val, lo, hi)
    if val < lo then
        return lo
    elseif val > hi then
        return hi
    else
        return val
    end
end

function M.new(host, port)
    local h = host or DEFAULT_HOST
    local p = port or DEFAULT_PORT
    return {
        host = h,
        port = p,
        count = 0,
    }
end

function M:endpoint()
    return "http://" .. format_addr(self.host, self.port)
end

function M:record(n)
    local step = clamp_value(n, 0, 100)
    self.count = self.count + step
    return self.count
end

local function sum_range(limit)
    local total = 0
    for i = 1, limit do
        total = total + i
    end
    return total
end

local function count_down(start)
    local cur = start
    local steps = 0
    while cur > 0 do
        cur = cur - 1
        steps = steps + 1
    end
    return steps
end

function M.describe(instance)
    if instance == nil then
        return "none"
    end
    return BANNER .. format_addr(instance.host, instance.port)
end

function M.is_valid(instance)
    if instance == nil then
        return false
    end
    if instance.port <= 0 then
        return false
    end
    return true
end

function M.encode_status(instance)
    local ok = M.is_valid(instance)
    if ok then
        return json.encode({ ok = true, url = instance:endpoint() })
    else
        return json.encode({ ok = false, url = "" })
    end
end

function main()
    local svc = M.new(DEFAULT_HOST, DEFAULT_PORT)
    local total = sum_range(10)
    local steps = count_down(5)
    svc:record(total + steps)
    return svc:endpoint()
end

return M
