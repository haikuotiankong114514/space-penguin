on run argv
    if (count of argv) is not 3 then error "需要三个参数。"
    set helper to item 1 of argv
    set op to item 2 of argv
    set req to item 3 of argv
    if op is "--usb-read" then
        set msg to "Space Penguin 需要临时访问飞智 USB 设备以读取配置。游戏输入将短暂中断。"
    else if op is "--usb-change" then
        set msg to "Space Penguin 需要临时访问飞智 USB 设备以执行刚确认的变更。"
    else
        error "不支持的操作。"
    end if
    set cmd to (quoted form of helper) & " " & (quoted form of op) & " " & (quoted form of req)
    with timeout of 900 seconds
        return do shell script cmd with administrator privileges with prompt msg
    end timeout
end run
