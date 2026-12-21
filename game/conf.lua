-- In --test mode any Lua error must exit nonzero instead of opening LÖVE's error screen.
for _, a in ipairs(arg or {}) do
  if a == "--test" then
    love.errorhandler = function(msg)
      io.stderr:write("FAIL  " .. debug.traceback(tostring(msg)) .. "\n")
      return 1
    end
  end
end

function love.conf(t)
  t.identity = "pixelforge-rpg"
  t.version = "11.5"
  t.window.title = "pixelforge RPG demo"
  t.window.width = 960
  t.window.height = 640
  t.window.resizable = true
  t.modules.physics = false
  t.modules.joystick = false
  t.modules.video = false
end
