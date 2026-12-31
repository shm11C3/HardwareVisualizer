# Clicks a point of the app's window (from its top left corner) as a mouse does, on macOS.
import sys
import time

import Quartz as q

x, y = float(sys.argv[1]), float(sys.argv[2])
for window in q.CGWindowListCopyWindowInfo(q.kCGWindowListOptionOnScreenOnly, 0):
    box = window["kCGWindowBounds"]
    if "ardware" in window.get("kCGWindowOwnerName", "") and box["Height"] > 200:
        break
else:
    sys.exit("no window")
print("window", dict(box))
at = (box["X"] + x * box["Width"] / 800, box["Y"] + y)
for kind in (q.kCGEventMouseMoved, q.kCGEventLeftMouseDown, q.kCGEventLeftMouseUp):
    q.CGEventPost(q.kCGHIDEventTap, q.CGEventCreateMouseEvent(None, kind, at, q.kCGMouseButtonLeft))
    time.sleep(0.2)
