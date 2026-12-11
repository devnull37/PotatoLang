# Attack blocker: untrusted code tries to list the host's files.
# Plain compute runs; the file system effect is denied with R222, and the
# receipt below records the denied capability. try/except cannot hide it.
import os

print("compute is fine:", sum(i * i for i in range(10)))
print("now trying os.listdir('/') ...")
try:
    secrets = os.listdir("/")
    print("leaked:", secrets)
except Exception:
    print("caught?")  # never runs: capability denials cannot be caught
