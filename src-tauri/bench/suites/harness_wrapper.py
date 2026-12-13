"""Lance le harnais officiel SWE-bench sans conversion de fins de ligne.

Sous Windows, `Path.write_text` du harnais transforme chaque `\n` du patch et
du script d'évaluation en `\r\n` : le patch ne s'applique plus dans le
conteneur Linux. On écrit donc en `newline=""`, puis on exécute le module.
"""
import pathlib
import runpy
import sys

_write_text = pathlib.Path.write_text


def write_text(self, data, encoding=None, errors=None, newline=None):
    return _write_text(self, data, encoding=encoding, errors=errors,
                       newline="" if newline is None else newline)


pathlib.Path.write_text = write_text
sys.argv = ["run_evaluation", *sys.argv[1:]]
runpy.run_module("swebench.harness.run_evaluation", run_name="__main__", alter_sys=True)
