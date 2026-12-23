@echo off
rem pipe1621: how cmd.exe runs the two sides of a pipe and the command of
rem for /f (#1621). Each section starts with "== name"; run it as
rem   cmd /d /c pipe1621.cmd > out.txt 2>&1
rem in an empty folder (it makes files there).
cd /d "%~dp0"
if not exist work1621 md work1621
cd work1621

echo == cmdline-simple
echo %%cmdcmdline%% | findstr .
echo == cmdline-redirect
echo %%cmdcmdline%% 2>nul | findstr .
echo == cmdline-block
(echo %%cmdcmdline%%) | findstr .
echo == cmdline-block-seq
(echo one & echo %%cmdcmdline%%) | findstr .
echo == cmdline-cond
(ver >nul && echo %%cmdcmdline%% || echo no) | findstr .
echo == cmdline-if
if 1==1 (echo %%cmdcmdline%%) else (echo no) | findstr .
echo == cmdline-for
for %%i in (a) do @echo %%i %%cmdcmdline%% | findstr .
echo == cmdline-for-body-pipe
for %%i in (a b) do echo %%i %%cmdcmdline%% | findstr .
echo == cmdline-right
echo x | (set /p R= & echo %%cmdcmdline%%)
echo == cmdline-forf
for /f "delims=" %%a in ('echo %%cmdcmdline%%') do echo [%%a]
echo == cmdline-forf-ext
for /f "delims=" %%a in ('findstr /n "^" nonexist1621 2^>^&1 ^& echo %%cmdcmdline%%') do echo [%%a]
echo == cmdline-three
echo %%cmdcmdline%% | findstr . | findstr .
echo == cmdline-three-mid
echo x | (findstr . & echo %%cmdcmdline%%) | findstr .

echo == carets
echo a^&b | findstr .
echo a^^^&b | findstr .
echo "a&b" | findstr .
(echo c^&d) | findstr .
echo e^|f | findstr .
echo g^>h | findstr .
echo == percent-twice
set P1621=pct
echo %%P1621%% [%%NOPE1621%%] | findstr .
for /f "delims=" %%a in ('echo %%P1621%% [%%NOPE1621%%]') do echo [%%a]

echo == set-left
set X1621=before
set X1621=left| findstr .
echo [%X1621%]
(set X1621=block& echo in-block) | findstr .
echo [%X1621%]
echo == set-right
set R1621=before
echo right| set /p R1621=
echo [%R1621%]
echo x | set R1621=rset
echo [%R1621%]
echo == set-forf
set F1621=before
for /f %%a in ('set F1621^=forf ^& echo y') do echo [%%a]
echo [%F1621%]
echo == cd-left
cd
(md sub1621 2>nul & cd sub1621 & cd) | findstr .
cd

echo == errorlevel
cmd /c exit 7 | cmd /c exit 0
echo a %errorlevel%
cmd /c exit 0 | cmd /c exit 6
echo b %errorlevel%
cmd /c exit 9
echo x | rem
echo c %errorlevel%
cmd /c exit 9
echo x | echo y
echo d %errorlevel%
cmd /c exit 9
echo x | ver >nul
echo e %errorlevel%
cmd /c exit 9
echo x | (cmd /c exit 4)
echo f %errorlevel%
cmd /c exit 9
dir nonexist1621 2>nul | findstr .
echo g %errorlevel%
cmd /c exit 9
echo x | dir nonexist1621 2>nul
echo h %errorlevel%
cmd /c exit 3 | cmd /c exit 4 || echo i or-ran %errorlevel%
cmd /c exit 3 | cmd /c exit 0 && echo j and-ran %errorlevel%
cmd /c exit 9
echo x | set /a 5+0 >nul
echo k %errorlevel%
cmd /c exit 9
echo x | (exit /b 5)
echo l %errorlevel%
cmd /c exit 9
echo x | exit 6
echo m %errorlevel%
cmd /c exit 9
echo x | set R1621=z
echo n %errorlevel%
cmd /c exit 9
echo x | findstr nomatch
echo o %errorlevel%
cmd /c exit 9
for /f %%a in ('cmd /c exit 5') do echo never
echo p %errorlevel%
cmd /c exit 9
for /f %%a in ('echo z ^& cmd /c exit 5') do echo [%%a]
echo q %errorlevel%
cmd /c exit 9
for /f %%a in ('dir nonexist1621 2^>nul') do echo [%%a]
echo r %errorlevel%

echo == exit-left
(echo e1 & exit 3 & echo e2) | findstr .
echo still here %errorlevel%
echo == label-left
call :sub1621 | findstr .
echo after-call %errorlevel%
goto :afterlabel
:sub1621
echo in sub
goto :eof
:afterlabel

echo == delayed
setlocal enabledelayedexpansion
set V1621=val
echo !V1621! | findstr .
(echo !V1621!) | findstr .
for %%i in (1) do (echo !V1621! %%i) | findstr .
for /f "delims=" %%a in ('echo !V1621!') do echo [%%a]
echo x | (set /p W= & echo !V1621!)
echo ^^!V1621^^! | findstr .
endlocal

echo == big
(for /l %%i in (1,1,20000) do @echo line %%i) | find /c "line"
for /f %%a in ('for /l %%i in ^(1^,1^,20000^) do @echo %%i') do set LAST1621=%%a
echo last %LAST1621%

echo == reader-gone
(for /l %%i in (1,1,3000) do @(echo line %%i& echo %%i>last1621.txt)) 2>err1621.txt | cmd /c exit 0
echo exit %errorlevel%
type last1621.txt
find /c /v "" < err1621.txt
for /f "delims=" %%a in ('more +0 err1621.txt ^| findstr /n "^" ^| findstr /b "1: 2: 3:"') do echo [%%a]
echo == reader-gone-echo
(echo first& ping -n 2 127.0.0.1 >nul & echo second& echo second-done>done1621.txt) 2>err1621b.txt | cmd /c exit 0
echo exit %errorlevel%
type done1621.txt
type err1621b.txt
echo == reader-gone-type
for /l %%i in (1,1,2000) do @echo line %%i>>big1621.txt
type big1621.txt 2>err1621c.txt | cmd /c exit 0
echo exit %errorlevel%
type err1621c.txt
echo == reader-gone-dir
for /l %%i in (1,1,300) do @echo.>f%%i.txt
(dir /s & echo dir-done %errorlevel%>dir1621.txt) 2>err1621d.txt | cmd /c exit 0
type dir1621.txt
type err1621d.txt

rem Round 2.
echo == cmdline-redirs
echo %%cmdcmdline%% <nul >>app1621.txt 2>&1 | findstr .
type app1621.txt
(echo %%cmdcmdline%%) <nul 2>nul | findstr .
(echo %%cmdcmdline%%)>>app1621b.txt | findstr .
type app1621b.txt
echo == if-else-pipe
if 1==1 (echo then) else (echo no) | findstr /n .
if 1==2 (echo then) else (echo else) | findstr /n .
echo == delayed-for-simple
setlocal enabledelayedexpansion
set V1621=val
for %%i in (1) do echo !V1621! %%i | findstr .
endlocal
echo == reader-gone-type-then
(type big1621.txt & echo after-type>t1621.txt) 2>e1621t.txt | cmd /c exit 0
type t1621.txt
type e1621t.txt
echo == reader-gone-dir-or
(dir /s || echo dir-failed>d1621b.txt) 2>e1621d.txt | cmd /c exit 0
type d1621b.txt
type e1621d.txt
echo == reader-gone-dir-lines
(dir /s
echo after-dir-line>d1621c.txt) | cmd /c exit 0
type d1621c.txt
echo == reader-gone-dir-plain
(dir & echo after-dir-plain>d1621d.txt) | cmd /c exit 0
type d1621d.txt
echo == reader-gone-set
(set & echo after-set>s1621.txt) 2>e1621s.txt | cmd /c exit 0
type s1621.txt
type e1621s.txt
echo == reader-gone-errorlevel
(cmd /c exit 7& ping -n 2 127.0.0.1>nul & echo b& call echo el=%%^errorlevel%%>el1621.txt) 2>nul | cmd /c exit 0
type el1621.txt
(cmd /c exit 7& ping -n 2 127.0.0.1>nul & echo b|| call echo or=%%^errorlevel%%>el1621b.txt) 2>nul | cmd /c exit 0
type el1621b.txt
(ping -n 2 127.0.0.1>nul & type big1621.txt|| call echo tor=%%^errorlevel%%>el1621c.txt) 2>nul | cmd /c exit 0
type el1621c.txt

rem Round 3 (#1630, #1631, #1632): what a |, &, &&, || or a redirection
rem after an if or for body belongs to; if and for written out for the
rem child cmd; %cmdcmdline% of a cmd started by a batch file; type's
rem failure into a pipe whose reader is gone and ERRORLEVEL.
echo == prec-if-noelse
if 1==1 (echo then) | findstr /n .
if 1==1 echo then | findstr /n .
if 1==2 echo then | findstr /n .
echo == prec-if-else-simple
if 1==2 (echo t) else echo e | findstr /n .
if 1==1 (echo t) else echo e | findstr /n .
echo == prec-if-else-if
if 1==2 (echo a) else if 1==1 (echo b) else (echo c) | findstr /n .
if 1==1 (echo a) else if 1==1 (echo b) else (echo c) | findstr /n .
echo == prec-if-amp
if 1==1 (echo t) else (echo e) & echo after1
if 1==2 (echo t) else (echo e) & echo after2
if 1==1 (echo t) & echo after3
if 1==2 (echo t) & echo after4
if 1==2 echo t & echo after5
if 1==1 echo t & echo after6
echo == prec-if-andor
if 1==1 (echo t) else (echo e) && echo and1
if 1==2 (echo t) else (echo e) && echo and2
if 1==1 (echo t) && echo and3
if 1==2 (echo t) && echo and4
if 1==2 (echo t) || echo or5
if 1==2 (echo t) else (dir nonexist1621 2>nul) || echo or6
if 1==1 (dir nonexist1621 2>nul) else (echo e) || echo or7
if 1==2 echo t || echo or8
if 1==1 dir nonexist1621 2>nul || echo or9
echo == prec-if-redirect
if 1==1 (echo t1) else (echo e1) >r1630a.txt
type r1630a.txt
if 1==2 (echo t2) else (echo e2) >r1630b.txt
type r1630b.txt
if 1==1 (echo t3) >r1630c.txt
type r1630c.txt
echo == prec-for
for %%i in (a b) do (echo %%i) | findstr /n .
for %%i in (a b) do (echo %%i) & echo after-for1
for %%i in (a b) do echo %%i & echo after-for2
for %%i in (a b) do (echo %%i) && echo and-for3
for %%i in (a b) do (dir nonexist1621 2>nul) || echo or-for4
for %%i in (nomatch1630*) do (echo %%i) & echo after-for5
for %%i in (a b) do (echo %%i) >r1630d.txt
type r1630d.txt
echo == cmdline-if-child
(if 1==1 echo %%cmdcmdline%%) | findstr .
(if 1==1 (echo %%cmdcmdline%%) else (echo no)) | findstr .
(if 1==2 (echo no) else echo %%cmdcmdline%%) | findstr .
(if /i not "a"=="B" echo %%cmdcmdline%%) | findstr .
(if exist nul echo %%cmdcmdline%%) | findstr .
(if defined P1621 echo %%cmdcmdline%%) | findstr .
(if not errorlevel 1 echo %%cmdcmdline%%) | findstr .
(if cmdextversion 1 echo %%cmdcmdline%%) | findstr .
(if 1 equ 1 echo %%cmdcmdline%%) | findstr .
(if 1 lss 2 echo %%cmdcmdline%%) | findstr .
(if "a" neq "b" echo %%cmdcmdline%%) | findstr .
(if 1==1 echo %%cmdcmdline%% 2>nul) | findstr .
(if 1==1 (echo %%cmdcmdline%%) 2>nul) | findstr .
(if 1==1 (echo %%cmdcmdline%% & echo two)) | findstr .
if 1==2 (echo no) else (echo %%cmdcmdline%%) | findstr .
if 1==2 (echo no) else echo %%cmdcmdline%% | findstr .
echo == cmdline-for-child
(for %%i in (@@) do echo %%cmdcmdline%%) | findstr .
(for %%i in (@@) do (echo %%cmdcmdline%%)) | findstr .
(for %%i in (@@) do @echo %%cmdcmdline%%) | findstr .
(for /l %%i in (7,1,7) do echo %%cmdcmdline%%) | findstr .
(for /f "delims=" %%i in ("@@") do echo %%cmdcmdline%%) | findstr .
(for /f %%i in ("@@") do echo %%cmdcmdline%%) | findstr .
(for /d %%i in (sub1621) do echo %%cmdcmdline%%) | findstr .
(for /r sub1621 %%i in (@@) do echo %%cmdcmdline%%) | findstr .
(for %%i in (@@) do echo %%cmdcmdline%% 2>nul) | findstr .
(@echo %%cmdcmdline%%) | findstr .
echo == cmdline-started
echo [%cmdcmdline%]
cmd /c echo [%%cmdcmdline%%]
cmd.exe   /d   /c   "echo [%%cmdcmdline%%]"
"%ComSpec%" /c echo [%%cmdcmdline%%]
%ComSpec% /c echo [%%cmdcmdline%%]
cmd/c echo [%%cmdcmdline%%]
set CMDCMDLINE=mine1631
echo [%CMDCMDLINE%]
set CMDCMDLINE=
echo == reader-gone-type-errorlevel
(ping -n 2 127.0.0.1>nul & cmd /c exit 7& type big1621.txt|| call echo tor7=%%^errorlevel%%>el1632a.txt) 2>nul | cmd /c exit 0
type el1632a.txt
(ping -n 2 127.0.0.1>nul & cmd /c exit 7& type big1621.txt& call echo tafter7=%%^errorlevel%%>el1632b.txt) 2>nul | cmd /c exit 0
type el1632b.txt
(ping -n 2 127.0.0.1>nul & type big1621.txt&& echo tand>el1632c.txt|| echo tor>el1632c.txt) 2>nul | cmd /c exit 0
type el1632c.txt
(ping -n 2 127.0.0.1>nul & cmd /c exit 7& type big1621.txt nonexist1632|| call echo tor2=%%^errorlevel%%>el1632d.txt) 2>nul | cmd /c exit 0
type el1632d.txt
(ping -n 2 127.0.0.1>nul & cmd /c exit 7& type nonexist1632 big1621.txt|| call echo tor3=%%^errorlevel%%>el1632e.txt) 2>nul | cmd /c exit 0
type el1632e.txt
rem Round 4 (#1656, #1658, #1619).
echo == slash-word-program
> b1656.cmd echo @echo [%%0] [%%1] [%%*]
cmd/c echo [%%cmdcmdline%%]
cmd.exe/c echo [%%cmdcmdline%%]
"cmd"/c echo [%%cmdcmdline%%]
"cmd.exe"/c echo [%%cmdcmdline%%]
%ComSpec%/c echo [%%cmdcmdline%%]
"%ComSpec%"/c echo [%%cmdcmdline%%]
C:\Windows\system32\cmd/c echo [%%cmdcmdline%%]
cmd/c/d echo [%%cmdcmdline%%]
C:/Windows/system32/cmd.exe /c echo [%%cmdcmdline%%]
"C:/Windows/system32/cmd.exe" /c echo [%%cmdcmdline%%]
C:\Windows/system32/cmd.exe /c echo [%%cmdcmdline%%]
C:\Windows\system32/cmd.exe /c echo [%%cmdcmdline%%]
echo == slash-word-builtin
echo/
echo/x
echo/ x
echo//x
echo/on
echo.
dir/b b1656.cmd
dir/b/a-d b1656.cmd
cd/d C:\Windows
cd
cd/d "%~dp0work1621"
cd
set/a 1+2
echo.
rem/ nothing
echo == echo-for
echo on
echo top
if 1==1 echo topif
for %%i in (a b) do echo %%i
for %%i in (a b) do @echo q%%i
for %%i in (a b) do (echo %%i)
for %%i in (a) do (echo %%i & echo y)
for %%i in (a) do echo %%i >nul
for %%i in (a) do echo %%i 2>nul & echo z
for %%i in (a) do echo %%i && echo and
for %%i in (a) do if %%i==a echo yes
for %%i in (a) do if not %%i==b (echo yes) else echo no
for /l %%i in (1,1,2) do rem %%i
for %%i in (a) do for %%j in (b) do echo %%i%%j
for %%i in (a) do (
echo %%i
echo two
)
for /f "delims=" %%i in ("x y") do echo %%i
for %%i in (a) do   echo   spaced
for %%i in (a) do echo.%%i
for %%i in (nomatch1658*) do echo none
@for %%i in (a) do echo quietfor %%i
@echo off
echo == echo-for-pipe
echo on
for %%i in (a b) do echo %%i | findstr .
(for %%i in (a) do echo %%i) | findstr .
@echo off
echo == drive-dirs
cd /d "%~dp0work1621"
if exist gone1619 rd gone1619
echo [%=C:%] [%=Q:%]
cd /d C:\Windows
cd /d "%~dp0work1621"
echo [%=C:%] [%=D:%]
cmd /c echo [%%=C:%%] [%%=D:%%]
cmd /c "C: & cd"
cd C:\Users
cd
echo [%=C:%]
cmd /c "cd C:"
cmd /c cmd /c "C: & cd"
C:
cd
D:
cd
md gone1619
cd gone1619
C:
rd "%~dp0work1621\gone1619"
D:
cd
echo [%=D:%]
cd /d "%~dp0work1621"
C:
md C:\gone1619b
cd C:\gone1619b
cd /d "%~dp0work1621"
rd C:\gone1619b
cmd /c "C: & cd"
cd /d "%~dp0work1621"
Q:
echo el=%errorlevel%
set | findstr /b "="
cmd /c exit 7
echo [%=ExitCode%] [%=ExitCodeAscii%]
echo == slash-word-call
cmd /d /c "call b1656/x y" & call echo el=%%^errorlevel%%
cmd /d /c "call b1656.cmd/x y" & call echo el=%%^errorlevel%%
cmd /d /c "call "b1656"/x y" & call echo el=%%^errorlevel%%
cmd /d /c "call .\b1656/x" & call echo el=%%^errorlevel%%
cmd /d /c "call ..\work1621\b1656/x" & call echo el=%%^errorlevel%%
cmd /d /c "call b1656 /x y" & call echo el=%%^errorlevel%%
cmd /d /c "nofound1656/x" & call echo el=%%^errorlevel%%
cmd /d /c "sub1656\nofound/x" & call echo el=%%^errorlevel%%
cmd /d /c "findstr/b @echo b1656.cmd" & call echo el=%%^errorlevel%%
echo == slash-word-path
if not exist x1656 md x1656
copy /y %ComSpec% x1656\p1656.exe >nul
cmd /d /c ".\b1656/x y" & call echo el=%%^errorlevel%%
cmd /d /c "x1656\p1656/c echo [%%^cmdcmdline%%]" & call echo el=%%^errorlevel%%
cmd /d /c "x1656\p1656.exe/c echo [%%^cmdcmdline%%]" & call echo el=%%^errorlevel%%
cmd /d /c ".\x1656\p1656 /c echo [%%^cmdcmdline%%]" & call echo el=%%^errorlevel%%
cmd /d /c "x1656/p1656.exe /c echo [%%^cmdcmdline%%]" & call echo el=%%^errorlevel%%
cmd /d /c ""x1656\p1656.exe"/c echo [%%^cmdcmdline%%]" & call echo el=%%^errorlevel%%
cmd /d /c ""x1656/p1656.exe" /c echo [%%^cmdcmdline%%]" & call echo el=%%^errorlevel%%
cmd /d /c ""x1656\p1656/c" echo [%%^cmdcmdline%%]" & call echo el=%%^errorlevel%%
cmd /d /c "call %ComSpec%/c echo [%%^cmdcmdline%%]" & call echo el=%%^errorlevel%%
cmd /d /c "call x1656\p1656/c echo [%%^cmdcmdline%%]" & call echo el=%%^errorlevel%%
cmd /d /c "%ComSpec%/c echo x" & call echo el=%%^errorlevel%%
cmd /d /c "p1656/c echo [%%^cmdcmdline%%]" & call echo el=%%^errorlevel%%
cmd /d /c "x1656\nofound1656/x" & call echo el=%%^errorlevel%%
set "PATH=%PATH%;%CD%\x1656"
cmd /d /c "p1656/c echo [%%^cmdcmdline%%]" & call echo el=%%^errorlevel%%
echo == end
rem A batch file called with its name cut at a / does not come back
rem (run 51330440715): the last line this file runs.
call b1656.cmd/x y
echo after-call-ext
