#!/usr/bin/env bash
# Set up the engine like a new user would and make a song: try-engine.sh
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d)
# A minute of drums and bass, made up here so there's no music to download.
python=$(command -v python3 || command -v python)
"$python" - "$work/Test - Beat.wav" <<'PYTHON'
import array, math, random, sys, wave
rate, beat = 44100, 0.5
random.seed(1)
sound = array.array("d", bytes(8 * rate * 60))
def add(at, seconds, shape):
    start = int(at * rate)
    for i in range(min(int(seconds * rate), len(sound) - start)):
        sound[start + i] += shape(i / rate)
for n in range(1, 118):
    add(n * beat, 0.3, lambda t: 0.8 * math.sin(2 * math.pi * (50 * t + 8 * (1 - math.exp(-30 * t)))) * math.exp(-12 * t) if n % 2 == 0 else 0.5 * random.uniform(-1, 1) * math.exp(-18 * t))
    for half in (0, 0.25):
        add(n * beat + half, 0.06, lambda t: 0.15 * random.uniform(-1, 1) * math.exp(-60 * t))
    note = (55, 55, 82.4, 73.4)[n // 4 % 4]
    add(n * beat, 0.45, lambda t: 0.25 * math.sin(2 * math.pi * note * t) * math.exp(-3 * t))
with wave.open(sys.argv[1], "wb") as out:
    out.setparams((1, 2, rate, 0, "NONE", ""))
    out.writeframes(array.array("h", (int(max(-1, min(1, s)) * 32000) for s in sound)).tobytes())
PYTHON
target/release/chartmaker setup --parts drums
target/release/chartmaker make "$work/Test - Beat.wav" --output "$work/songs" --parts drums
for file in notes.mid song.ini song.ogg drums.ogg; do test -s "$work/songs/Test - Beat/$file"; done
target/release/chartmaker list "$work/songs" | grep -q "Test - Beat (Current)"
if [ -n "${LOCALAPPDATA:-}" ]; then
  # Test machines have Microsoft's C++ files already, so see whose get used.
  (cd "$(cygpath "$LOCALAPPDATA")/yarg-chartmaker/engine" && bin/node.exe -e '
    require("onnxruntime-node");
    const used = process.report.getReport().sharedObjects.filter((f) => /msvcp140|vcruntime140/i.test(f));
    console.log(used.join("\n"));
    if (used.length < 5 || !used.every((f) => /onnxruntime-node/.test(f))) process.exit(1);
  ')
fi
rm -r "$work"
echo "It makes songs."
