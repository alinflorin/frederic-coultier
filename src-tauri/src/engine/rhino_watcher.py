# Runs once inside Rhino and stays: a timer on the interface thread looks in the spool folder for requests
# (N.go, with the script in N.src) and runs the wrapper on each, in this same Rhino. SPOOL is set above by external.rs.
import os, glob, time
import Rhino
import scriptcontext as sc
import Eto.Forms as ef

with open(os.path.join(SPOOL, "wrapper.py"), encoding="utf-8") as _f:
    _WRAPPER = compile(_f.read(), "wrapper", "exec")
_last = [time.time()]


def _tick(sender, args):
    try:
        if os.path.exists(os.path.join(SPOOL, "quit")) or time.time() - _last[0] > 900:
            sender.Stop()
            sc.doc.Modified = False
            Rhino.RhinoApp.Exit()
            return
        for go in sorted(glob.glob(os.path.join(SPOOL, "*.go"))):
            n = os.path.basename(go)[:-3]
            os.remove(go)
            _last[0] = time.time()
            for o in list(sc.doc.Objects):  # every script starts from an empty document
                sc.doc.Objects.Delete(o, True)
            for key, ext in (("CAD_SRC", "src"), ("CAD_OUT", "stl"), ("CAD_ERR", "err"), ("CAD_ECHO", "echo")):
                os.environ[key] = os.path.join(SPOOL, n + "." + ext)
            exec(_WRAPPER, {"__name__": "wrapper", "_KEEP": True})
    except BaseException:
        pass


_timer = ef.UITimer()
_timer.Interval = 0.2
_timer.Elapsed += _tick
_timer.Start()
sc.sticky["openrscad_timer"] = _timer  # kept alive
open(os.path.join(SPOOL, "ready"), "w").close()
