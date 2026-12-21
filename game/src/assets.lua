-- Loads a pixelforge game export (docs/game-format.md): game.json, runtime maps, sprite sheets.
local json = require("lib.json")

local A = {}

local function readJson(path)
  local text, err = love.filesystem.read(path)
  assert(text, ("can't read %s: %s"):format(path, tostring(err)))
  return json.decode(text)
end

-- root: folder holding game.json, relative to the game folder (default "assets").
function A.load(root)
  local self = { root = root, maps = {}, sheets = {}, images = {} }
  self.game = readJson(root .. "/game.json")
  assert(self.game.format == "pixelforge-game/1", "not a pixelforge game export")
  return setmetatable(self, { __index = A })
end

function A:image(path)
  if not self.images[path] then
    self.images[path] = love.graphics.newImage(self.root .. "/" .. path)
  end
  return self.images[path]
end

-- A map with quads for its tileset and lookups the game needs.
function A:map(name)
  if self.maps[name] then return self.maps[name] end
  local path = self.game.maps[name]
  assert(path, "no map " .. tostring(name))
  local m = readJson(self.root .. "/" .. path)
  assert(m.format == "pixelforge-runtime/1", name .. ": not a runtime map")
  m.cols, m.rows = m.size[1], m.size[2]
  m.tw, m.th = m.tile[1], m.tile[2]
  m.image = self:image(m.tileset.image)
  local iw, ih = m.image:getDimensions()
  m.quads = {}
  for t = 0, m.tileset.count - 1 do
    local cx, cy = t % m.tileset.columns, math.floor(t / m.tileset.columns)
    m.quads[t] = love.graphics.newQuad(cx * m.tw, cy * m.th, m.tw, m.th, iw, ih)
  end
  self.maps[name] = m
  return m
end

-- A sprite sheet with quads per frame.
function A:sheet(name)
  if self.sheets[name] then return self.sheets[name] end
  local path = self.game.sprites[name]
  if not path then return nil end
  local s = readJson(self.root .. "/" .. path)
  s.image = self:image(s.image)
  local iw, ih = s.image:getDimensions()
  s.quads = {}
  for i, f in ipairs(s.frames) do
    s.quads[i - 1] = love.graphics.newQuad(f.x, f.y, f.w, f.h, iw, ih)
  end
  self.sheets[name] = s
  return s
end

-- The animation to play: "<anim>_<dir>", then "<anim>", then idle variants, then any.
function A.pickAnim(sheet, anim, dir)
  local a = sheet.anims
  return a[anim .. "_" .. dir] or a[anim] or a["idle_" .. dir] or a.idle or select(2, next(a))
end

-- Frame index for an animation after `t` seconds.
function A.frameAt(sheet, an, t)
  local n = an.to - an.from + 1
  local total = 0
  for i = an.from, an.to do total = total + sheet.frames[i + 1].duration end
  local ms = t * 1000
  if an.loop then ms = ms % math.max(total, 1) elseif ms >= total then return an.to end
  for i = an.from, an.to do
    ms = ms - sheet.frames[i + 1].duration
    if ms < 0 then return i end
  end
  return an.from + n - 1
end

return A
