import struct
import sys
from pathlib import Path

output = Path(sys.argv[1])
output.mkdir(exist_ok=True, parents=True)
for path in Path("app/art/companion/frames").glob("pal*.mesh"):
    data = path.read_bytes()
    count = struct.unpack_from("<I", data)[0]
    end = 4 + count * 6
    with (output / path.with_suffix(".obj").name).open("w") as model:
        for x, y, z in struct.iter_unpack("<hhh", data[4:end]):
            print("v", x / 18000, -z / 18000, y / 18000, file=model)
        for a, b, c in struct.iter_unpack("<HHH", data[end:]):
            print("f", a + 1, b + 1, c + 1, file=model)
