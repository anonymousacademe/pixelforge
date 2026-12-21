-- A small top-down RPG on a pixelforge export: walk on a grid, talk to NPCs, read signs, open
-- chests, take doors between maps, and fight turn-based battles in encounter zones.
-- Everything placed in the editor comes from the export's markers (docs/game-format.md).
local Assets = require("src.assets")

local Game = {}
Game.__index = Game

local SCALE = 3
local STEP_TIME = 0.16 -- seconds per cell
local DIRS = { up = { 0, -1 }, down = { 0, 1 }, left = { -1, 0 }, right = { 1, 0 } }
local KEYS = { up = "up", w = "up", down = "down", s = "down", left = "left", a = "left", right = "right", d = "right" }
local CONFIRM = { space = true, ["return"] = true, z = true, e = true }

local function cellOf(k) return math.floor(k.x), math.floor(k.y) end

local function inside(k, x, y)
  if k.shape == "rect" then
    return x >= k.x and x < k.x + k.w and y >= k.y and y < k.y + k.h
  end
  local cx, cy = cellOf(k)
  return cx == x and cy == y
end

local function split(text, sep)
  local out = {}
  for part in (text .. sep):gmatch("(.-)" .. sep:gsub("%p", "%%%0")) do
    part = part:gsub("^%s+", ""):gsub("%s+$", "")
    if part ~= "" then out[#out + 1] = part end
  end
  return out
end

function Game.new(root, seed)
  local self = setmetatable({}, Game)
  self.assets = Assets.load(root or "assets")
  self.rng = love.math.newRandomGenerator(seed or os.time())
  self.font = love.graphics.newFont(14)
  self.opened = {} -- "map/marker" -> true for opened chests
  self.defeated = {} -- "map/marker" -> true for beaten enemies
  self.inventory = {}
  self.gold = 0
  self.hp, self.maxHp = 30, 30
  self.state = "walk" -- walk | talk | battle
  self.time = 0
  local start = self.assets.game.start
  local first = start and start.map or next(self.assets.game.maps)
  self:enter(first, start and start.marker)
  self.home = { map = self.mapName, x = self.p.x, y = self.p.y }
  return self
end

-- Load a map and put the player on a marker (or its start/first spawn).
function Game:enter(name, markerName)
  self.mapName = name
  self.map = self.assets:map(name)
  local m = self.map
  assert(m.orientation == "orthogonal", "the RPG demo plays top-down maps; " .. name .. " is " .. m.orientation)
  self.solid = m.levels[1].solid
  self.npcs = {}
  local spot
  for _, k in ipairs(m.markers) do
    local beaten = k.type == "enemy" and self.defeated[name .. "/" .. k.name]
    if (k.type == "npc" or k.type == "chest" or k.props.sprite) and not beaten then
      local x, y = cellOf(k)
      self.npcs[#self.npcs + 1] = { k = k, x = x, y = y, dir = k.props.facing or "down",
        sheet = k.props.sprite and self.assets:sheet(k.props.sprite) }
    end
    if k.name == markerName then spot = k end
    if not spot and k.type == "spawn" and markerName == nil then spot = k end
  end
  local x, y = 0, 0
  if spot then x, y = cellOf(spot) end
  self.p = self.p or { dir = "down", sheet = self.assets:sheet("hero") }
  self.p.x, self.p.y, self.p.fx, self.p.fy, self.p.moving = x, y, x, y, nil
end

function Game:blocked(x, y)
  local m = self.map
  if x < 0 or y < 0 or x >= m.cols or y >= m.rows then return true end
  if self.solid[y * m.cols + x + 1] == 1 then return true end
  for _, n in ipairs(self.npcs) do
    if n.x == x and n.y == y and n.k.type ~= "door" then return true end
  end
  return false
end

function Game:actorAt(x, y)
  for _, n in ipairs(self.npcs) do
    if n.x == x and n.y == y then return n end
  end
end

-- Try to move one cell. Returns true if the move started.
function Game:step(dir)
  local p = self.p
  if self.state ~= "walk" or p.moving then return false end
  p.dir = dir
  local d = DIRS[dir]
  local nx, ny = p.x + d[1], p.y + d[2]
  if self:blocked(nx, ny) then
    local foe = self:actorAt(nx, ny)
    if foe and foe.k.type == "enemy" then self:startBattle(foe.k.props.sprite or "enemy", foe) end
    return false
  end
  p.moving = { fromX = p.x, fromY = p.y, t = 0 }
  p.x, p.y = nx, ny
  return true
end

-- Finish the current step at once (tests).
function Game:settle()
  if self.p.moving then self:arrive() end
end

function Game:markersAt(x, y)
  local out = {}
  for _, k in ipairs(self.map.markers) do
    if inside(k, x, y) then out[#out + 1] = k end
  end
  return out
end

-- End of a step: doors, then random encounters.
function Game:arrive()
  local p = self.p
  p.moving, p.fx, p.fy = nil, p.x, p.y
  for _, k in ipairs(self:markersAt(p.x, p.y)) do
    if (k.type == "door" or k.type == "warp") and k.props.to_map then
      self:enter(k.props.to_map, k.props.to)
      return
    end
  end
  for _, k in ipairs(self:markersAt(p.x, p.y)) do
    if k.type == "encounter" and self.rng:random() < (tonumber(k.props.rate) or 0.1) then
      local enemies = split(k.props.enemies or "", ",")
      if #enemies > 0 then self:startBattle(enemies[self.rng:random(#enemies)]) end
      return
    end
  end
end

function Game:say(pages)
  self.state, self.pages, self.page = "talk", pages, 1
end

-- Act on the cell the player faces.
function Game:interact()
  if self.state ~= "walk" or self.p.moving then return end
  local d = DIRS[self.p.dir]
  local x, y = self.p.x + d[1], self.p.y + d[2]
  for _, k in ipairs(self:markersAt(x, y)) do
    if k.type == "enemy" then
      self:startBattle(k.props.sprite or "enemy", self:actorAt(x, y))
      return k
    elseif k.type == "npc" then
      for _, n in ipairs(self.npcs) do
        if n.k == k then n.dir = ({ up = "down", down = "up", left = "right", right = "left" })[self.p.dir] end
      end
      self:say(split(k.props.dialogue or "...", "|"))
      return k
    elseif k.type == "sign" then
      self:say(split(k.props.text or "", "|"))
      return k
    elseif k.type == "chest" then
      local key = self.mapName .. "/" .. k.name
      if self.opened[key] then
        self:say({ "It's empty." })
      else
        self.opened[key] = true
        local found = {}
        if k.props.item then
          self.inventory[#self.inventory + 1] = k.props.item
          found[#found + 1] = k.props.item
        end
        if k.props.gold then
          self.gold = self.gold + tonumber(k.props.gold)
          found[#found + 1] = k.props.gold .. " gold"
        end
        self:say({ "You found " .. (#found > 0 and table.concat(found, " and ") or "nothing") .. "!" })
      end
      return k
    end
  end
end

-- Battles: one enemy, Attack or Run.
function Game:startBattle(enemy, foe)
  local hp = self.rng:random(8, 14)
  self.battle = { enemy = enemy, foe = foe, sheet = self.assets:sheet(enemy), hp = hp, maxHp = hp, choice = 1,
    log = "A wild " .. enemy .. " appears!" }
  self.state = "battle"
end

function Game:battleAction(action)
  local b = self.battle
  if not b then return end
  if b.over then
    self.battle, self.state = nil, "walk"
    if b.lost then
      self.hp = self.maxHp
      self:enter(self.home.map)
      self.p.x, self.p.y, self.p.fx, self.p.fy = self.home.x, self.home.y, self.home.x, self.home.y
    end
    return
  end
  if action == "run" then
    if self.rng:random() < 0.6 then
      b.log, b.over = "You got away.", true
      return
    end
    b.log = "Couldn't escape!"
  else
    local dmg = self.rng:random(3, 6)
    b.hp = math.max(0, b.hp - dmg)
    b.log = ("You hit the %s for %d."):format(b.enemy, dmg)
    if b.hp == 0 then
      local gold = self.rng:random(2, 6)
      self.gold = self.gold + gold
      b.log, b.over, b.won = ("The %s is defeated! You got %d gold."):format(b.enemy, gold), true, true
      if b.foe then -- an enemy standing on the map stays gone
        self.defeated[self.mapName .. "/" .. b.foe.k.name] = true
        for i, n in ipairs(self.npcs) do
          if n == b.foe then table.remove(self.npcs, i) break end
        end
      end
      return
    end
  end
  local hit = self.rng:random(1, 4)
  self.hp = math.max(0, self.hp - hit)
  b.log = b.log .. (" The %s hits you for %d."):format(b.enemy, hit)
  if self.hp == 0 then
    b.log, b.over, b.lost = "You fainted... You wake up back home.", true, true
  end
end

function Game:keypressed(key)
  if self.state == "talk" then
    if CONFIRM[key] then
      self.page = self.page + 1
      if self.page > #self.pages then self.state, self.pages = "walk", nil end
    end
  elseif self.state == "battle" then
    local b = self.battle
    if KEYS[key] == "up" or KEYS[key] == "down" then b.choice = 3 - b.choice end
    if CONFIRM[key] then self:battleAction(b.choice == 1 and "attack" or "run") end
  elseif CONFIRM[key] then
    self:interact()
  end
end

function Game:update(dt)
  self.time = self.time + dt
  local p = self.p
  if p.moving then
    p.moving.t = p.moving.t + dt / STEP_TIME
    if p.moving.t >= 1 then
      self:arrive()
    else
      local t = p.moving.t
      p.fx = p.moving.fromX + (p.x - p.moving.fromX) * t
      p.fy = p.moving.fromY + (p.y - p.moving.fromY) * t
    end
  end
  if self.state == "walk" and not p.moving and not self.scripted then
    for key, dir in pairs(KEYS) do
      if love.keyboard.isDown(key) then
        if not self:step(dir) then p.dir = dir end
        break
      end
    end
  end
end

-- Drawing -----------------------------------------------------------------------------------

function Game:drawSprite(sheet, x, y, anim, dir, t)
  local m = self.map
  local px, py = (x + 0.5) * m.tw, (y + 1) * m.th -- bottom center of the cell
  if not sheet then
    love.graphics.setColor(0.55, 0.36, 0.18)
    love.graphics.rectangle("fill", px - 6, py - 11, 12, 9)
    love.graphics.setColor(1, 1, 1)
    return
  end
  local an = Assets.pickAnim(sheet, anim, dir)
  local f = Assets.frameAt(sheet, an, t)
  local flip = (dir == "left" and not sheet.anims[anim .. "_left"] and sheet.anims[anim .. "_right"]) and -1 or 1
  love.graphics.draw(sheet.image, sheet.quads[f], px, py, 0, flip, 1, sheet.anchor[1], sheet.anchor[2])
end

function Game:roofHidden()
  local m = self.map
  local i = self.p.y * m.cols + self.p.x + 1
  for _, l in ipairs(m.levels[1].layers) do
    if l.role == "roof" and l.data[i] >= 0 then return true end
  end
  return false
end

function Game:drawLayers(roles, skipRoof)
  local m = self.map
  for _, l in ipairs(m.levels[1].layers) do
    if l.visible and roles[l.role] and not (skipRoof and l.role == "roof") then
      for y = 0, m.rows - 1 do
        for x = 0, m.cols - 1 do
          local t = l.data[y * m.cols + x + 1]
          if t >= 0 then love.graphics.draw(m.image, m.quads[t], x * m.tw, y * m.th) end
        end
      end
    end
  end
end

function Game:drawWorld()
  local m, p = self.map, self.p
  local w, h = love.graphics.getDimensions()
  local vw, vh = w / SCALE, h / SCALE
  local cx = math.max(0, math.min((p.fx + 0.5) * m.tw - vw / 2, m.cols * m.tw - vw))
  local cy = math.max(0, math.min((p.fy + 0.5) * m.th - vh / 2, m.rows * m.th - vh))
  if m.cols * m.tw < vw then cx = (m.cols * m.tw - vw) / 2 end
  if m.rows * m.th < vh then cy = (m.rows * m.th - vh) / 2 end
  love.graphics.push()
  love.graphics.scale(SCALE)
  love.graphics.translate(-math.floor(cx), -math.floor(cy))
  self:drawLayers({ ground = true, deco = true })
  local actors = {}
  for _, n in ipairs(self.npcs) do actors[#actors + 1] = { y = n.y, n = n } end
  actors[#actors + 1] = { y = p.fy, player = true }
  table.sort(actors, function(a, b) return a.y < b.y end)
  for _, a in ipairs(actors) do
    if a.player then
      self:drawSprite(p.sheet, p.fx, p.fy, p.moving and "walk" or "idle", p.dir, self.time)
    else
      self:drawSprite(a.n.sheet, a.n.x, a.n.y, "idle", a.n.dir, self.time)
    end
  end
  self:drawLayers({ above = true, roof = true }, self:roofHidden())
  love.graphics.pop()
end

function Game:box(x, y, w, h)
  love.graphics.setColor(0.06, 0.06, 0.14, 0.92)
  love.graphics.rectangle("fill", x, y, w, h, 6)
  love.graphics.setColor(0.9, 0.9, 1)
  love.graphics.setLineWidth(2)
  love.graphics.rectangle("line", x, y, w, h, 6)
  love.graphics.setColor(1, 1, 1)
end

function Game:drawBattle()
  local w, h = love.graphics.getDimensions()
  local b = self.battle
  love.graphics.clear(0.12, 0.16, 0.22)
  love.graphics.setColor(0.2, 0.32, 0.2)
  love.graphics.ellipse("fill", w / 2, h * 0.5, 160, 40)
  love.graphics.setColor(1, 1, 1)
  if b.sheet and not b.won then
    local an = Assets.pickAnim(b.sheet, "idle", "down")
    local f = Assets.frameAt(b.sheet, an, self.time)
    local k = math.max(2, math.floor(170 / b.sheet.frame[2]))
    love.graphics.draw(b.sheet.image, b.sheet.quads[f], w / 2, h * 0.5, 0, k, k, b.sheet.anchor[1], b.sheet.anchor[2])
  end
  love.graphics.setFont(self.font)
  self:box(20, 20, 240, 50)
  love.graphics.print(("%s  HP %d/%d"):format(b.enemy, b.hp, b.maxHp), 34, 36)
  self:box(20, h - 150, w - 40, 130)
  love.graphics.printf(b.log, 40, h - 134, w - 260)
  love.graphics.print(("You  HP %d/%d"):format(self.hp, self.maxHp), w - 200, h - 134)
  if b.over then
    love.graphics.print("[Space] continue", w - 200, h - 60)
  else
    for i, label in ipairs({ "Attack", "Run" }) do
      love.graphics.print((b.choice == i and "> " or "  ") .. label, w - 200, h - 100 + i * 24)
    end
  end
end

function Game:draw()
  love.graphics.clear(0.1, 0.1, 0.12)
  if self.state == "battle" then return self:drawBattle() end
  self:drawWorld()
  love.graphics.setFont(self.font)
  local w, h = love.graphics.getDimensions()
  love.graphics.setColor(1, 1, 1, 0.85)
  love.graphics.print(("%s   HP %d/%d   Gold %d   Items: %s"):format(self.mapName, self.hp, self.maxHp, self.gold,
    #self.inventory > 0 and table.concat(self.inventory, ", ") or "none"), 10, 8)
  love.graphics.setColor(1, 1, 1)
  if self.state == "talk" then
    self:box(20, h - 130, w - 40, 110)
    love.graphics.printf(self.pages[self.page], 40, h - 112, w - 80)
    love.graphics.print(self.page < #self.pages and "[Space] more" or "[Space] close", w - 150, h - 44)
  end
end

return Game
