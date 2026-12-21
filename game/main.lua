-- pixelforge RPG demo: plays the maps and sprites exported by pixelforge into ./assets.
--   ./build.sh && love .        (build.sh exports ./art with pixelforge-cli)
--   love . --test --out=<dir>   scripted test with screenshots (see test/run.sh)
local Game = require("src.game")

local game, test

function love.load(args)
  love.graphics.setDefaultFilter("nearest", "nearest")
  local testing = false
  for _, a in ipairs(args) do
    if a == "--test" then testing = true end
  end
  game = Game.new("assets", testing and 7 or nil)
  if testing then
    test = require("test.test")
    test.start(game, args)
  end
end

function love.update(dt)
  game:update(dt)
  if test then test.update() end
end

function love.draw()
  game:draw()
end

function love.keypressed(key)
  if key == "escape" and game.state == "walk" then love.event.quit() end
  game:keypressed(key)
end
