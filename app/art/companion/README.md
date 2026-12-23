# Companions

The first 3D pets. The app no longer uses them: the rendered characters in `app/assets/character` replaced them. The meshes and pictures are in `frames`, and `pip.rs` and `companion.rs` are the code that drew them.

Run `python3 app/art/companion/collection.py` from the repository root with NumPy and scikit-image installed. This rebuilds the smooth body meshes and the shared velour texture.

Run `python3 app/art/companion/export.py /tmp/vouy-models` to open the shells in Blender as Wavefront OBJ files. Pico is pal0. Keep the order in `pip.rs` stable because Crew saves each character by number.

The desktop renderer adds expressions, color, props and movement at runtime. Each mesh starts with a little-endian u32 vertex count, then signed 16-bit XYZ triples scaled by 18,000 and unsigned 16-bit triangle triples. The texture is a 256 × 256 grayscale tile.
