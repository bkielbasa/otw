---
program: rterr2683.cpp
issues: [2683, 2671]
prints: "the error a thread keeps for the Windows Runtime: what a failed RoGetActivationFactory or RoActivateInstance leaves, RoOriginateError(W), RoOriginateLanguageException, RoTransformError(W), SetRestrictedErrorInfo, GetRestrictedErrorInfo, RoGetMatchingRestrictedErrorInfo, RoCaptureErrorContext, RoClearError and the reporting flags, beside SetErrorInfo and GetErrorInfo; the error object's interfaces, counts and contexts"
kept_as:
  - crates/otw-win32-core/src/win32/nt6/testdata/rterr2683-windows.txt
---

# rterr2683: `rterr2683.cpp`

Built and run by `rterr2683.yml` (copied to `.github/workflows` on a
throwaway branch `ci-2683`, deleted) on Windows Server 2025 and 2022, x64
and x86. Each scenario is a process of its own, a list of steps; a line is
a step and what came of it, and OTW's test takes the same steps. Windows'
own texts are not printed, only whether one is FormatMessage's, or its
length.

| Run | What it gave |
| --- | --- |
| 52457050209 | the first 106 scenarios, the same on all four |
| 52457451570 | those (the object's interfaces asked of an object there is), the contexts, the flags' other bits, the apartment's end: 128, the same on all four |
| 52459540671 | those, the interfaces' IIDs, and what a new error keeps of the one before: 144, the same on all four. 102 of them kept |

What it showed:

- **A RoGetActivationFactory or RoActivateInstance that fails leaves no
  error** (REGDB_E_CLASSNOTREG, E_NOINTERFACE, CO_E_NOTINITIALIZED), and
  one that was there stays: GetRestrictedErrorInfo then answers S_FALSE and
  a NULL pointer.
- There is one error a thread, the one SetErrorInfo and GetErrorInfo keep.
  GetRestrictedErrorInfo, GetErrorInfo and RoGetMatchingRestrictedErrorInfo
  all take it from the thread: asked again there is none. An object without
  IRestrictedErrorInfo is let go by GetRestrictedErrorInfo, which answers
  S_FALSE. Another thread has its own.
- RoOriginateError and its kind answer TRUE for a failure, FALSE for
  anything else (the error before stays). The object has the HRESULT,
  FormatMessage's text with its line end, and the text given, at most 512
  characters; without one, FormatMessage's again. Each call makes a new
  object. RoInitialize is not needed.
- RoTransformError: FALSE for equal HRESULTs and for two that are not
  failures; to a success the error is gone, to a failure a new one replaces
  it, without its exception. If the HRESULT before was the error's, the new
  one has it (GetPreviousLanguageExceptionErrorInfo); else it is let go.
- SetRestrictedErrorInfo gives the same object back; NULL clears; an object
  without the interface is E_INVALIDARG, and that is the thread's error
  then.
- RoGetMatchingRestrictedErrorInfo gives the thread's error if it is of the
  HRESULT, else a new one, the other let go; E_UNEXPECTED for a success.
  RoCaptureErrorContext does the same to the thread's error; E_INVALIDARG
  for a success, the error gone. (The error it replaces is never let go:
  the exception with it keeps its reference. Not so in OTW.)
- The reporting flags are the process's, 4 (USESETERRORINFO) from the
  start, up to 0xF. Errors originated and transformed are kept with bit 4
  and without bit 8 only; RoCaptureErrorContext keeps one whatever they
  are. What was kept before stays.
- The last RoUninitialize of the thread lets the error go.
- The object has IErrorInfo, IRestrictedErrorInfo, both
  ILanguageExceptionErrorInfo interfaces and IMarshal, not IAgileObject;
  GetReference gives NULL. CapturePropagationContext adds an object at the
  head of a list, each with the one before it.
- GetRestrictedErrorInfo(NULL), RoGetMatchingRestrictedErrorInfo(hr, NULL)
  and the object's methods with NULL fault, the error still there;
  RoGetErrorReportingFlags(NULL) is E_POINTER.
