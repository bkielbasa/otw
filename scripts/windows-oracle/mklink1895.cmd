@echo off
rem mklink1895: what cmd.exe's mklink and NET SESSION print and return
rem (#1895). Each section starts with "== name"; run it as
rem   cmd /d /c mklink1895.cmd > out.txt 2>&1
rem in an empty folder (it makes files there).
cd /d "%~dp0"
if exist work1895 rd /s /q work1895
md work1895
cd work1895
echo hello> target.txt
md targetdir

echo == usage
mklink
echo errorlevel=%errorlevel%
echo == one-arg
mklink only
echo errorlevel=%errorlevel%
echo == three-args
mklink a b c
echo errorlevel=%errorlevel%
echo == bad-switch
mklink /x a target.txt
echo errorlevel=%errorlevel%
echo == help
mklink /?
echo errorlevel=%errorlevel%
echo == file
mklink file.lnk target.txt
echo errorlevel=%errorlevel%
dir /a:l /b
echo == file-again
mklink file.lnk target.txt
echo errorlevel=%errorlevel%
echo == file-missing-target
mklink dangling.lnk nothere.txt
echo errorlevel=%errorlevel%
echo == dir
mklink /d dir.lnk targetdir
echo errorlevel=%errorlevel%
echo == dir-upper
mklink /D "dir two.lnk" "%cd%\targetdir"
echo errorlevel=%errorlevel%
echo == hard
mklink /h hard.txt target.txt
echo errorlevel=%errorlevel%
type hard.txt
echo == hard-again
mklink /h hard.txt target.txt
echo errorlevel=%errorlevel%
echo == hard-missing
mklink /h hard2.txt nothere.txt
echo errorlevel=%errorlevel%
echo == hard-dir
mklink /h hard3 targetdir
echo errorlevel=%errorlevel%
echo == hard-no-folder
mklink /h nofolder\hard4.txt target.txt
echo errorlevel=%errorlevel%
echo == junction
mklink /j junc targetdir
echo errorlevel=%errorlevel%
echo == junction-again
mklink /j junc targetdir
echo errorlevel=%errorlevel%
echo == junction-missing
mklink /j junc2 nothere
echo errorlevel=%errorlevel%
if exist junc2 echo junc2 exists
echo == two-switches
mklink /d /h both target.txt
echo errorlevel=%errorlevel%
echo == switch-after
mklink after.lnk target.txt /d
echo errorlevel=%errorlevel%
echo == listing
dir /a /b
echo == streams
call :streams usage
call :streams one only
call :streams bad /x a target.txt
call :streams made s1.lnk target.txt
call :streams taken s1.lnk target.txt
call :streams hardmissing /h s2.txt nothere.txt
call :streams parenpath "(x).lnk" target.txt
echo == relative-target-in-folder
md sub
mklink sub\rel.lnk ..\target.txt
echo errorlevel=%errorlevel%
mklink /h sub\relh.txt target.txt
echo errorlevel=%errorlevel%
type sub\relh.txt
echo == quoted-switch
mklink "/d" q.lnk targetdir
echo errorlevel=%errorlevel%
echo == net-session
net session
echo errorlevel=%errorlevel%
echo == net-session-redirected
net session > ns.txt 2> ns-err.txt
echo errorlevel=%errorlevel%
echo [out]
type ns.txt
echo [err]
type ns-err.txt
echo == net-nothing
net
echo errorlevel=%errorlevel%
echo == net-bogus
net bogus
echo errorlevel=%errorlevel%
echo == net-session-extra
net session \\nothere
echo errorlevel=%errorlevel%
echo == net-session-delete
net session /delete /y
echo errorlevel=%errorlevel%
echo == done
goto :eof

:streams
set name=%1
shift
if "%1"=="usage" (mklink > o.txt 2> e.txt) else mklink %1 %2 %3 > o.txt 2> e.txt
echo [%name%] errorlevel=%errorlevel%
echo [%name% out]
type o.txt
echo [%name% err]
type e.txt
goto :eof
