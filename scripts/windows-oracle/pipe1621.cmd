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
echo == end
