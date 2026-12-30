# GDS Preview

An offline, read-only GDSII custom editor for Orca desktop 1.4.248 or later. Open a `.gds`, `.gds2`, or `.gdsii` file in the workspace to preview it. No network access or external assets are used.

Choose any cell from the cell menu. Drag to pan, use the mouse wheel to zoom, and select **Zoom to fit** to reset the view. Toggle individual layer:datatype pairs or use **All on** and **All off**. The preview follows changes made to the file outside the editor.

The parser reads binary GDSII structures, boundaries, paths, text, single and array references, layers, coordinates, widths, path caps and extensions, and reference and text transforms. Unsupported records are skipped. Missing or cyclic references and malformed files produce a message instead of crashing the editor. Text is shown as a label; this is a preview rather than a sign-off geometry tool.

The test suite constructs a sample library in memory with a `TOP` cell containing a path on layer 2:1 and a reference to a `LEAF` cell with a polygon on layer 1:0.

Run `orca plugin validate . --json`, `orca plugin check . --json`, and `orca plugin test . --json` to verify the plugin.
