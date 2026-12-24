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
rem Round 5 (#1660, #1661, #1659, #1662).
cd /d "%~dp0work1621"
> c1660.cmd (echo @echo c [%%0] [%%1] [%%*]& echo @echo c-second)
> d1660.bat (echo @echo d [%%0] [%%1] [%%*]& echo @echo d-second)
> e1660.cmd echo @exit /b 5
if not exist s1660 md s1660
> s1660\c1660.cmd echo @echo s [%%0] [%%1]
echo == call-slash
call :w1660 "call c1660.cmd/x y"
call :w1660 "call c1660/x y"
call :w1660 "call d1660.bat/x y"
call :w1660 "call d1660/x y"
call :w1660 "call .\c1660.cmd/x y"
call :w1660 "call s1660\c1660/x"
call :w1660 "call c1660.cmd/"
call :w1660 "call c1660.cmd /x y"
call :w1660 "call c1660.cmd,x y"
call :w1660 "c1660.cmd/x y"
call :w1660 "c1660.cmd /x y"
call :w1660 "call e1660/x"
call :w1660 "call echo/x"
call :w1660 "call findstr/b @exit e1660.cmd"
> w1660.cmd (echo @call "c1660.cmd"/x y& echo @echo after-w)
> o1660.cmd (echo @call w1660.cmd& echo @echo back-o el=%%errorlevel%%)
echo -- quoted
cmd /d /c o1660.cmd
> w1660.cmd (echo @setlocal& echo @set V1660=in& echo @call c1660/x& echo @echo after-w)
> o1660.cmd (echo @set V1660=out& echo @call w1660.cmd& echo @echo back-o V=%%V1660%%)
echo -- setlocal
cmd /d /c o1660.cmd
> w1660.cmd (echo @call :sub& echo @echo after-sub& echo @goto :eof& echo :sub& echo @call c1660/x& echo @echo after-in-sub)
> o1660.cmd (echo @call w1660.cmd& echo @echo back-o)
echo -- label
cmd /d /c o1660.cmd
> w1660.cmd (echo @call c1660/x& echo @echo after-w)
> o1660.cmd (echo @call w1660.cmd& echo @echo back-o& echo @call w1660.cmd& echo @echo back-o2)
echo -- twice
cmd /d /c o1660.cmd
> o1660.cmd (echo @call w1660.cmd& echo @echo back-o)
> p1660.cmd (echo @call o1660.cmd& echo @echo back-p)
echo -- nested
cmd /d /c p1660.cmd
> w1660.cmd (echo @for %%%%i in (1 2^) do @call c1660/x%%%%i& echo @echo after-w)
echo -- for
cmd /d /c o1660.cmd
> w1660.cmd (echo @call c1660/x ^& echo same-line& echo @echo after-w)
echo -- same-line
cmd /d /c o1660.cmd
echo == cmd-switches
set "R1661=%~dp0run1661.exe"
"%R1661%" #C:/Windows/system32/cmd.exe /c echo [%%cmdcmdline%%]
"%R1661%" #x/c echo hi1 [%%cmdcmdline%%]
"%R1661%" #"x/c" echo hi2
"%R1661%" #x /c echo hi3
"%R1661%" #cmd.exe/c echo hi4
"%R1661%" #x/d/c echo hi5
"%R1661%" #cmd /d/c echo hi6
"%R1661%" #cmd /cecho hi7
"%R1661%" #cmd /c/d echo hi8
"%R1661%" #cmd /x /c echo hi9
"%R1661%" #cmd /xyz /c echo hi10
"%R1661%" #cmd foo /c echo hi11
"%R1661%" #cmd /d foo /c echo hi12
"%R1661%" #cmd foo/c echo hi13
"%R1661%" #cmd "/c" echo hi14
"%R1661%" #cmd "foo /c" echo hi15
"%R1661%" #cmd /C echo hi16
"%R1661%" #cmd -c echo hi17 <nul
"%R1661%" #cmd    /c   echo hi18
"%R1661%" #cmd /c echo hi19 /c x
"%R1661%" #cmd /c
"%R1661%" #cmd /c "echo hi20"
"%R1661%" #cmd /s /c "echo hi21"
"%R1661%" #cmd /s/c "echo hi22"
"%R1661%" #cmd /c ""echo" hi23"
"%R1661%" #cmd /c "echo "hi24" x"
"%R1661%" #cmd /s /c "echo "hi25" x"
"%R1661%" #cmd /v /c "set A=1& echo [!A!] hi26"
"%R1661%" #cmd /v:on /c "set A=1& echo [!A!] hi27"
"%R1661%" #cmd /von /c "set A=1& echo [!A!] hi28"
"%R1661%" #cmd /v:off /c "set A=1& echo [!A!] hi29"
"%R1661%" #cmd /v:x /c "set A=1& echo [!A!] hi30"
"%R1661%" #cmd /v:on/c "set A=1& echo [!A!] hi31"
"%R1661%" #cmd /q/v:on/c "set A=1& echo [!A!] hi32"
"%R1661%" #cmd /e:off /c "if defined PATH (echo ext hi33) else echo noext hi33"
"%R1661%" #cmd /e:on /c "if defined PATH (echo ext hi34) else echo noext hi34"
"%R1661%" #cmd /eoff /c "if defined PATH (echo ext hi35) else echo noext hi35"
"%R1661%" #cmd /x:off /c "if defined PATH (echo ext hi36) else echo noext hi36"
"%R1661%" #cmd /y /c "if defined PATH (echo ext hi37) else echo noext hi37"
"%R1661%" #cmd /a /c echo hi38
"%R1661%" #cmd /u /c echo hi39^>u1661.txt
for %%f in (u1661.txt) do echo size %%~zf
"%R1661%" #cmd /t:1f /c echo hi40
"%R1661%" #cmd /f:on /c echo hi41
"%R1661%" #cmd /q /c echo hi42
"%R1661%" #cmd /k echo hi43 <nul
"%R1661%" #cmd /d/k echo hi44 <nul
"%R1661%" #cmd echo hi45 <nul
"%R1661%" #cmd /q <nul
"%R1661%" #cmd /c c1660.cmd/x y
"%R1661%" #cmd /q /c c1660.cmd
"%R1661%" #cmd /c /q echo hi46
"%R1661%" #C:\Windows/system32/cmd.exe /d /c echo hi47
"%R1661%" #"C:\Windows\system32\cmd.exe" /d /c echo hi48 [%%cmdcmdline%%]
"%R1661%" #"a b/c" echo hi49
"%R1661%" #a"b/c" echo hi50
"%R1661%" #/c echo hi51
"%R1661%" #/d /c echo hi52
"%R1661%" #cmd/k echo hi53 <nul
"%R1661%" #cmd /c echo hi54 ^& echo hi54b
echo == exit-code
"%R1661%" env | findstr /v "=[A-Z]:="
cmd /c exit 7
echo [%=ExitCode%] [%=ExitCodeAscii%]
cmd /c exit 65
echo [%=ExitCode%] [%=ExitCodeAscii%]
ver >nul
echo after-ver [%=ExitCode%] [%=ExitCodeAscii%]
dir nofile1659 >nul 2>&1
echo after-dir el=%errorlevel% [%=ExitCode%] [%=ExitCodeAscii%]
call e1660.cmd
echo after-exitb el=%errorlevel% [%=ExitCode%] [%=ExitCodeAscii%]
call :exit1659 9
echo after-label el=%errorlevel% [%=ExitCode%] [%=ExitCodeAscii%]
"%R1661%" env | findstr /v "=[A-Z]:="
cmd /d /c echo child [%%=ExitCode%%] [%%=ExitCodeAscii%%]
echo after-child [%=ExitCode%] [%=ExitCodeAscii%]
cmd /c exit 97
echo [%=ExitCode%] [%=ExitCodeAscii%]
cmd /c exit 32
echo [%=ExitCode%] [%=ExitCodeAscii%]
cmd /c exit 126
echo [%=ExitCode%] [%=ExitCodeAscii%]
cmd /c exit 127
echo [%=ExitCode%] [%=ExitCodeAscii%]
cmd /c exit 128
echo [%=ExitCode%] [%=ExitCodeAscii%]
cmd /c exit 255
echo [%=ExitCode%] [%=ExitCodeAscii%]
cmd /c exit 321
echo [%=ExitCode%] [%=ExitCodeAscii%]
cmd /c exit -1
echo [%=ExitCode%] [%=ExitCodeAscii%]
cmd /c exit 48879
echo [%=ExitCode%] [%=ExitCodeAscii%]
cmd /c exit 0
echo [%=ExitCode%] [%=ExitCodeAscii%]
cmd /c exit 10
echo [%=ExitCode%] [%=ExitCodeAscii%]
cmd /c exit 9
echo [%=ExitCode%] [%=ExitCodeAscii%]
nofound1659
echo after-notfound el=%errorlevel% [%=ExitCode%] [%=ExitCodeAscii%]
findstr x1659 e1660.cmd
echo after-findstr el=%errorlevel% [%=ExitCode%] [%=ExitCodeAscii%]
cmd /c exit 66 | findstr x
echo after-pipe el=%errorlevel% [%=ExitCode%] [%=ExitCodeAscii%]
for /f %%a in ('cmd /c exit 67') do rem
echo after-forf el=%errorlevel% [%=ExitCode%] [%=ExitCodeAscii%]
cmd /c exit 68 & call echo same-line [%%=ExitCode%%] [%%=ExitCodeAscii%%]
setlocal enabledelayedexpansion
cmd /c exit 69 & echo delayed [!=ExitCode!] [!=ExitCodeAscii!]
endlocal
set "=ExitCode=x" 2>&1
echo after-set el=%errorlevel% [%=ExitCode%]
set =ExitCode 2>&1
echo [%=ExitCode:~-2%] [%=ExitCode:0=z%]
echo == echo-forms
echo on
if /I a==A echo ia
if /i not a==b echo nb
if exist c1660.cmd echo ex
if not exist nofile1662 echo nex
if defined PATH echo def
if not defined NOPE1662 echo ndef
if errorlevel 0 echo el0
if not errorlevel 1 echo nel1
if cmdextversion 2 echo cev
if 1 EQU 1 echo equ
if 1 neq 2 echo neq
if 1 LSS 2 echo lss
if /i a GEQ A echo geq
if not 1 GTR 2 echo ngtr
if "a b"=="a b" echo q
if exist c1660.cmd (echo ex2) else echo no
for /D %%d in (s16*) do echo %%d
for /R s1660 %%f in (*.cmd) do echo %%~nxf
for /F "tokens=1,2 delims=," %%a in ("x,y") do echo %%a %%b
for /F "usebackq delims=" %%a in (`echo z`) do echo %%a
for /f %%a in ('echo w') do echo %%a
for /f "eol=; tokens=2*" %%a in ("p q r s") do echo %%a %%b
(echo blk) >nul
(echo blk2) 2>nul >nul
(echo blk3
echo blk4) >nul
(echo l1
echo l2
)
ver
echo
rem
rem   spaced
setlocal
endlocal
cd
verify
set X1662=1
call echo c
   echo   lead
echo x>nul
@echo off
rem Round 6 (#1661, #1662).
echo == md-switches
cd /d "%~dp0work1621"
if not exist m1661 md m1661
cd m1661
md.exe /c x1
echo el=%errorlevel%
md /c
echo el=%errorlevel%
md /x x2
echo el=%errorlevel%
md x3 /c
echo el=%errorlevel%
md "x4 /c"
echo el=%errorlevel%
md .exe" /c echo x5
echo el=%errorlevel%
md x6" /c
echo el=%errorlevel%
md "a6/b6"
echo el=%errorlevel%
md x7/c
echo el=%errorlevel%
md x8 -c
echo el=%errorlevel%
dir /b /s /ad
cd ..
echo == not-found-exit
cmd /d /c nofound1662 & call echo el=%%^errorlevel%%
cmd /d /c /d echo x & call echo el=%%^errorlevel%%
cmd /d /c nofound1662/x & call echo el=%%^errorlevel%%
cmd /d /c sub1662\nofound & call echo el=%%^errorlevel%%
cmd /d /c "nofound1662 & echo after" & call echo el=%%^errorlevel%%
cmd /d /c "/d" & call echo el=%%^errorlevel%%
/d
echo el=%errorlevel%
nofound1662/x
echo el=%errorlevel%
echo == verify
verify
verify on
verify
verify off
verify x
echo el=%errorlevel%
rem Round 7 (#1842): what find counts and prints for "" and for files
rem that are not text (NULs, Ctrl+Z, CR or LF alone, a long line).
echo == find-empty-string
type nul > f0.txt
call :hex1842 f1.txt "61 0d 0a 62 0d 0a 63"
call :hex1842 f2.txt "61 0a 62 0a 63 0a"
call :hex1842 f3.dat "4d 5a 00 00 90 00 0a 00 00 1a 00 78 79 7a 0d 0a 00 41 42"
call :hex1842 f4.txt "61 0d 0a 1a 0d 0a 62 0d 0a"
call :hex1842 f6.dat "78 00 79 0d 0a 7a 0d 0a"
call :hex1842 f7.txt "61 0d 62 0d 63"
set s1842=xxxxxxxxxx
for /l %%i in (1,1,9) do call set s1842=%%s1842%%%%s1842%%
> f5.txt (echo %s1842%& echo end)
set s1842=
for %%f in (f0.txt f1.txt f2.txt f3.dat f4.txt f5.txt f6.dat f7.txt) do (
  echo -- %%f
  find /c /v "" %%f
  call echo el=%%^errorlevel%%
  find /c "" %%f
  call echo el=%%^errorlevel%%
)
echo -- lines
find /v "" f3.dat
find /v "" f4.txt
find /v "" f7.txt
find /n /v "" f6.dat
echo -- hits
find /c "AB" f3.dat
find /c "xyz" f3.dat
find /c "y" f6.dat
find /c "b" f4.txt
find /c "end" f5.txt
find /c "c" f7.txt
echo -- stdin
find /c /v "" < f3.dat
type f3.dat | find /c /v ""
find /c /v "" < f4.txt
echo -- exe
find /c /v "" %SystemRoot%\System32\notepad.exe
powershell -NoProfile -Command "$b=[IO.File]::ReadAllBytes('%SystemRoot%\System32\notepad.exe'); 'bytes=' + $b.Length + ' lf=' + ($b | ? {$_ -eq 10}).Count + ' nul=' + ($b | ? {$_ -eq 0}).Count + ' firstsub=' + [Array]::IndexOf($b,[byte]26) + ' firstlf=' + [Array]::IndexOf($b,[byte]10)"
rem LF alone ("a\nb\nc\n" counted 1): of an odd and an even length, a
rem UTF-16 file with and without its BOM.
echo == find-lf
call :hex1842 g1.txt "61 0a 62 0a 63"
call :hex1842 g2.txt "61 62 0a 63 64 0a 65 66 0a"
call :hex1842 g3.txt "61 62 63 64 0a 65 66 67 68 0a"
call :hex1842 g4.txt "61 0a 62 0a 63 0a 64 0a"
call :hex1842 g5.txt "ff fe 61 00 0d 00 0a 00 62 00 0d 00 0a 00"
call :hex1842 g6.txt "61 00 0d 00 0a 00 62 00 0d 00 0a 00"
call :hex1842 g7.txt "61 00 0a 00 62 00"
call :hex1842 g8.txt "41 42 0a 00 43 44 0a"
for %%f in (g1.txt g2.txt g3.txt g4.txt g5.txt g6.txt g7.txt g8.txt) do (
  echo -- %%f
  find /c /v "" %%f
  find /n /v "" %%f
  find /c /v "" < %%f
)
echo == end
rem A batch file called with its name cut at a / does not come back
rem (run 51330440715): the last line this file runs.
call b1656.cmd/x y
echo after-call-ext
goto :eof

:w1660
rem Writes w1660.cmd running %1 then "echo after-w", runs it from o1660.cmd.
> w1660.cmd (echo @%~1& echo @echo after-w el=%%errorlevel%%)
> o1660.cmd (echo @call w1660.cmd& echo @echo back-o el=%%errorlevel%%)
echo -- %~1
cmd /d /c o1660.cmd
goto :eof

:exit1659
exit /b %1

:hex1842
rem Makes %1 of the bytes %2 (hex, blank-separated).
> h1842.hex echo %~2
certutil -f -decodehex h1842.hex %1 > nul
goto :eof
