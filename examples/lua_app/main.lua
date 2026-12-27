local maze = require("tools")
local grid = {
    "S  #   E",
    "## # ###",
    "   #   #",
    " # ### #",
    " # D   #",
    " # #### ",
    " K #    ",
    "   # ## "
}
local route = assert(maze.solve(grid), "no route")
print("Maze 8x8 | S=start K=key D=door E=exit")
print(maze.draw(grid, route))
print("Shortest path: " .. (#route - 1) .. " moves")
