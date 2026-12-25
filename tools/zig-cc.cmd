@echo off
setlocal enabledelayedexpansion
set "ARGS=%*"
set "ARGS=!ARGS:x86_64-pc-windows-gnu=x86_64-windows-gnu!"
zig cc -fno-sanitize=undefined !ARGS!
