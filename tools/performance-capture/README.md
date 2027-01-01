# Measuring tools for Performance Analysis

The throwaway tools behind the results in
[#3215](https://github.com/shm11C3/HardwareVisualizer/issues/3215). They are kept so
that the measurements can be repeated. They are not part of the product, were written for
one PC, and must not be merged into `main`.

Recordings and `PresentMon-2.6.1-x64.exe` are not included. Get PresentMon from
[its releases](https://github.com/GameTechDev/PresentMon/releases) and check its hash.

| Folder or file                               | Purpose                                                                                                                                                                            |
| -------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `reccost/`                                   | What each part of recording frames costs a game: `run.ps1 rehearse`, then `run.ps1 game [process name]`. `eval.js` computes the result. Needs Performance Log Users, or `-Elevate` |
| `capclient/`                                 | Drives a capture in a service: `one` with test programs, `game` with a real game. `old/` holds clients of earlier versions of the protocol, which no longer compile                |
| `thr-run.ps1`, `thr-elev.ps1`                | Run a client against a temporary service beside the installed one, and remove everything afterwards. Ask for administrator rights                                                  |
| `game-eval.js`, `rr.js`, `own0.js`, `top.js` | Evaluate the recordings of `capclient`                                                                                                                                             |
| `impact/`                                    | Loads whose speed shows what a recording costs them                                                                                                                                |
| `thr/`                                       | The first recorder of thread events (`rec`), a program with known delays (`fix`) and their analysis                                                                                |
| `replay2/`                                   | Runs recorded events through `thread_history.rs`. It needs the version from #3604. Copy that file over the one on this branch to build it                                          |

## Before running

- The scripts expect one working folder, passed as `$S`, with the built tools,
  `presentmon-dl/` for PresentMon and `svc-build/` for the service.
- Build the temporary service and the client with `HARDVIZ_TEST_SERVICE_NAME` and
  `HARDVIZ_TEST_PIPE_NAME`, so that they never reach the installed service. The name of the
  service is in `thr-elev.ps1`.
- Do not use them with a game that has anti-cheat software.
