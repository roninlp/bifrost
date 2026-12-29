#!/usr/bin/env bash
# Run as a regular Linux user. Requires user namespaces, /dev/net/tun,
# bubblewrap, iproute2 and Python 3. No host network changes or polkit prompts.
set -euo pipefail
if [[ $# != 2 || $EUID == 0 ]]; then
    echo "Usage as an unprivileged user: $0 path/to/bifrost-tun path/to/sing-box" >&2
    exit 2
fi
stage=$(mktemp -d)
trap 'rm -rf -- "$stage"' EXIT
install -m 700 "$1" "$stage/helper"
install -m 700 "$2" "$stage/sing-box"

# The private sysfs mount must reflect the test network namespace. The helper
# sees its expected root-owned /usr/bin/sing-box only inside the sandbox.
timeout 45 unshare --user --map-root-user --mount --net --pid --fork --mount-proc \
    sh -ec 'mount -t sysfs -o ro sysfs /sys; ip link set lo up; exec "$@"' sh \
    bwrap --uid 0 --gid 0 --unshare-pid --die-with-parent --unshare-ipc \
    --cap-add CAP_NET_ADMIN --clearenv --setenv PATH /usr/bin \
    --dev /dev --dev-bind /dev/net/tun /dev/net/tun --ro-bind /sys /sys \
    --proc /proc --tmpfs /tmp --ro-bind /usr/lib /usr/lib \
    --symlink usr/lib /lib --symlink usr/lib64 /lib64 --ro-bind /usr/lib64 /usr/lib64 \
    --ro-bind /usr/bin/ip /usr/bin/ip --ro-bind /usr/bin/python3 /usr/bin/python3 \
    --ro-bind "$stage/sing-box" /usr/bin/sing-box --ro-bind "$stage/helper" /helper \
    /usr/bin/python3 -u - <<'PY'
import json
import os
import subprocess as sp
import time


def routes():
    return [
        sp.check_output(["ip", "-j", family, *args])
        for family in ("-4", "-6")
        for args in (["route", "show", "table", "all"], ["rule", "show"])
    ]


assert set(os.listdir("/sys/class/net")) == {"lo"}
sp.run(["ip", "link", "add", "up0", "type", "dummy"], check=True)
sp.run(["ip", "addr", "add", "192.0.2.2/24", "dev", "up0"], check=True)
sp.run(["ip", "link", "set", "up0", "up"], check=True)
sp.run(["ip", "route", "add", "default", "via", "192.0.2.1"], check=True)
time.sleep(2)  # Wait for IPv6 duplicate address detection on the dummy link.
baseline = routes()
for action in ("reject", "disconnect", "cancel", "crash"):
    process = sp.Popen(["/helper"], stdin=sp.PIPE, stdout=sp.PIPE,
                       env={"PKEXEC_UID": "1000"}, text=True)
    request = {"tun": {"enabled": True, "integration": "linux_helper"},
               "port": 80 if action == "reject" else 20808}
    process.stdin.write(json.dumps(request) + "\n")
    process.stdin.flush()
    if action == "reject":
        assert "nonprivileged" in process.stdout.readline()
        assert process.wait(timeout=5) != 0
    elif action != "cancel":
        reply = process.stdout.readline().strip()
        assert reply == "READY", reply
        assert os.path.exists("/sys/class/net/bifrost0/tun_flags")
        assert routes() != baseline
    if action == "crash":
        process.kill()
    process.stdin.close()
    status = process.wait(timeout=8)
    if action in ("disconnect", "cancel"):
        assert status == 0
    for _ in range(50):
        if not os.path.exists("/sys/class/net/bifrost0") and routes() == baseline:
            break
        time.sleep(0.1)
    else:
        raise RuntimeError(f"Network state was not restored after {action}")
    print(f"{action} passed")
PY
