local M = {}
local directions = {{1, 0}, {0, 1}, {-1, 0}, {0, -1}}

function M.solve(grid)
    local height, width = #grid, #grid[1]
    local start
    for y, row in ipairs(grid) do
        assert(#row == width, "ragged grid")
        local x = row:find("S")
        if x then start = {x=x, y=y, key=false} end
    end
    assert(start, "no start")

    -- A cell can be visited once before and once after picking up the key.
    local queue, seen, head = {}, {}, 1
    local function push(x, y, key, parent)
        local id = (y-1)*width + x + (key and width*height or 0)
        if seen[id] then return end
        seen[id] = true
        queue[#queue+1] = {x=x, y=y, key=key, parent=parent}
    end
    push(start.x, start.y, false)
    while head <= #queue do
        local cell = queue[head]
        head = head + 1
        if grid[cell.y]:sub(cell.x, cell.x) == "E" then
            local route = {}
            while cell do
                route[#route+1] = cell
                cell = cell.parent
            end
            return route
        end
        for _, d in ipairs(directions) do
            local x, y = cell.x + d[1], cell.y + d[2]
            if x >= 1 and x <= width and y >= 1 and y <= height then
                local ch = grid[y]:sub(x, x)
                if ch ~= "#" and (ch ~= "D" or cell.key) then
                    push(x, y, cell.key or ch == "K", cell)
                end
            end
        end
    end
    return nil
end

function M.draw(grid, route)
    local rows = {table.unpack(grid)}
    for _, step in ipairs(route) do
        local x, row = step.x, rows[step.y]
        if row:sub(x, x) == " " then
            rows[step.y] = row:sub(1,x-1) .. "." .. row:sub(x+1)
        end
    end
    return table.concat(rows, "\n")
end

return M
