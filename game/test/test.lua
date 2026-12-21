-- Scripted test: `love . --test --out=<dir>` (see test/run.sh). Walks the demo through every
-- marker type (start, NPC, sign, chest, doors, encounter + battle), checks collision from the
-- export, saves screenshots, and exits 1 on any failure.
local T = {}
local game, co, outDir, shotDone
local failures, passes = {}, 0

local function check(cond, msg)
  if cond then passes = passes + 1; print("ok    " .. msg)
  else failures[#failures + 1] = msg; print("FAIL  " .. msg) end
end

local function frames(n) for _ = 1, n or 2 do coroutine.yield() end end

local function shot(name)
  frames(2)
  shotDone = false
  love.graphics.captureScreenshot(function(img)
    local f = assert(io.open(outDir .. "/" .. name .. ".png", "wb"))
    f:write(img:encode("png"):getString())
    f:close()
    shotDone = true
  end)
  while not shotDone do coroutine.yield() end
  print("shot  " .. name)
end

local function go(dir)
  local ok = game:step(dir)
  game:settle()
  return ok
end

local function place(x, y, dir)
  local p = game.p
  p.x, p.y, p.fx, p.fy, p.moving, p.dir = x, y, x, y, nil, dir or p.dir
end

local function at(map, x, y, label)
  local p = game.p
  check(game.mapName == map and p.x == x and p.y == y,
    ("%s: on %s at %d,%d (got %s %d,%d)"):format(label, map, x, y, game.mapName, p.x, p.y))
end

local function press(key) game:keypressed(key) end

local function script()
  -- Start point from the export.
  at("meadow", 2, 10, "start marker")
  shot("1_start")

  -- Collision: water terrain and rocks are solid; open grass isn't.
  check(game:blocked(6, 8), "water is solid")
  check(game:blocked(12, 10), "rock is solid")
  check(not game:blocked(2, 2), "grass is walkable")
  check(game:blocked(-1, 5), "map edge blocks")

  -- NPC: blocks its cell, talks in pages.
  check(go("right"), "walk right")
  check(not go("right"), "NPC blocks the way")
  game:interact()
  check(game.state == "talk" and #game.pages == 3, "elder talks (3 pages)")
  shot("2_dialogue")
  for _ = 1, 3 do press("space") end
  check(game.state == "walk", "dialogue closes")

  -- Sign.
  check(go("down"), "walk down")
  game.p.dir = "down"
  game:interact()
  check(game.state == "talk" and game.pages[1]:find("Slime Field"), "sign text")
  press("space")

  -- Chest: once.
  place(9, 10, "right")
  game:interact()
  check(game.inventory[1] == "Potion", "chest gives a Potion")
  press("space")
  game:interact()
  check(game.pages[1] == "It's empty.", "chest opens once")
  press("space")

  -- Door to the field.
  place(22, 9, "right")
  check(go("right"), "step onto the door")
  at("field", 1, 10, "door leads to the field's arrival marker")
  shot("3_field")

  -- A slime standing in the field: walking into it starts a battle; beaten, it's gone.
  local seen = 0
  for _, n in ipairs(game.npcs) do if n.k.type == "enemy" then seen = seen + 1 end end
  check(seen == 4, "four enemies stand in the field")
  place(7, 7, "right")
  check(not go("right"), "the slime blocks the way")
  check(game.state == "battle" and game.battle.foe ~= nil, "bumping into a slime starts a battle")
  while game.battle and not game.battle.over do game:battleAction("attack") end
  local won = game.battle.won
  press("space")
  if won then
    check(not game:blocked(8, 7), "the beaten slime is gone")
  else
    game.hp = game.maxHp
    game:enter("field", "from meadow")
  end

  -- Encounter zone: random battles while walking (rate forced to 1 for the test).
  for _, k in ipairs(game.map.markers) do if k.type == "encounter" then k.props.rate = 1 end end
  local steps = 0
  place(10, 2)
  while game.state ~= "battle" and steps < 200 do
    go(steps % 20 < 10 and "right" or "left")
    steps = steps + 1
  end
  check(game.state == "battle", ("battle starts in the encounter zone (after %d steps)"):format(steps))
  check(game.battle and (game.battle.enemy == "slime" or game.battle.enemy == "bat"), "the enemy comes from the zone's list")
  shot("4_battle")
  local turns = 0
  while game.battle and not game.battle.over and turns < 50 do
    game:battleAction("attack")
    turns = turns + 1
  end
  check(game.battle and game.battle.over, "battle ends")
  shot("5_battle_end")
  press("space")
  check(game.state == "walk", "back to walking")

  -- And back through the other door.
  if game.mapName == "field" then
    place(1, 10, "left")
    check(go("left"), "step onto the door back")
    at("meadow", 22, 9, "door back to the meadow")
  end
  shot("6_back")
end

function T.start(g, args)
  game = g
  game.scripted = true
  for _, a in ipairs(args) do
    local v = a:match("^%-%-out=(.+)$")
    if v then outDir = v end
  end
  assert(outDir, "pass --out=<dir>")
  co = coroutine.create(script)
end

function T.update()
  if not co then return end
  local ok, err = coroutine.resume(co)
  if not ok then
    io.stderr:write("FAIL  " .. debug.traceback(co, err) .. "\n")
    love.event.quit(1)
    co = nil
  elseif coroutine.status(co) == "dead" then
    print(("%d passed, %d failed"):format(passes, #failures))
    love.event.quit(#failures > 0 and 1 or 0)
    co = nil
  end
end

return T
