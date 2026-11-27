local json = require("lib.json")
local util = require "util"

--- A queue.
local Queue = {}
Queue.__index = Queue
MAX = 10

function Queue.new(limit)
  return setmetatable({ items = {}, limit = limit }, Queue)
end

function Queue:push(x)
  validate(x)
  table.insert(self.items, util.wrap(x))
  return self:size()
end

function Queue:size() return #self.items end

local function validate(x) assert(x ~= nil) end
local helper = function(a) return json.encode(a) end

describe("Queue", function()
  it("pushes", function() Queue.new(1):push(2) end)
end)

return Queue
