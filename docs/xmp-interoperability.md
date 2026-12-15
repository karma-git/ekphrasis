# Adobe Camera Raw XMP feasibility

This design review covers basic global settings in Adobe Camera Raw and
Lightroom presets or sidecars. Ekphrasis currently imports standalone 3D LUTs.
It does not read or write XMP. The table compares field representations, with
no claim of a live Adobe rendering comparison.

## What can travel in both directions

Use the [Camera Raw namespace](https://developer.adobe.com/xmp/docs/XMPNamespaces/crs/)
(`http://ns.adobe.com/camera-raw-settings/1.0/`) and resolve RDF properties by
namespace URI. A property may appear as an attribute or child element of
`rdf:Description`. Inspect the process version before selecting the tone controls.
The following candidates target the Process 2012 family and the
[Ekphrasis recipe schema](recipes.md).

| Camera Raw property | Into a recipe | Back into XMP |
| --- | --- | --- |
| `Exposure2012` | `adjust.exposure` in EV. Warn on values outside −2 to +2. | Emit the signed EV value. RAW and rendered sRGB have different highlight headroom. |
| `Contrast2012`, `Highlights2012`, `Shadows2012` | Corresponding `adjust` sliders in −100 to +100. | Copy the signed sliders, flagging the different tone response. |
| `Saturation`, `Vibrance` | Corresponding `adjust` sliders in −100 to +100. | Copy the signed sliders. The vibrance weighting varies by renderer. |
| `IncrementalTemperature`, `IncrementalTint` | For relative edits on rendered RGB, map to `adjust.temperature` and `adjust.tint` as approximate signed offsets. | Export relative edits for rendered RGB only. Never infer a Kelvin value from a relative slider. |
| `WhiteBalance`, `Temperature`, `Tint` | Camera-dependent RAW white balance needs a known source illuminant, profile and baseline. Preserve these fields separately or skip with a warning. | Restore unchanged values only with the original context. Do not write a new absolute setting. |
| `ToneCurvePV2012`, with optional `Red`, `Green`, `Blue` suffixes | Read ordered `rdf:Seq` entries of `x, y`, divide by 255, map to `curves.rgb`, `r`, `g`, `b`. Validate 2–32 points with strictly increasing x. | Round coordinates multiplied by 255. Reject duplicate x after quantization. Interpolation may differ. |
| `HueAdjustment*`, `SaturationAdjustment*`, `LuminanceAdjustment*` | Map Red, Orange, Yellow, Green, Aqua, Blue, Purple and Magenta to the corresponding v3 `hsl.bands`. Saturation and luminance are signed percentages. Adobe hue sliders need calibration per band to become degrees. | Copy saturation and luminance as approximate sliders. Skip hue until an inverse calibration exists. |

For example, exposure `+0.50` and contrast `-12` can become
`{"op":"adjust","exposure":0.5,"contrast":-12}`. A curve point `128, 153`
becomes `[0.50196078, 0.6]` and rounds back to the same pair. That verifies the
numeric encoding only. Camera profiles, rendering order, masks and local
corrections can produce different pixels even with identical global values.

## Proposed first implementation

1. Read only the fields above with a bounded XML parser. Disable DTDs and
   external entity resolution. Preserve the distinction between absent and zero.
2. Emit a new preset file on explicit export. Never rewrite a source sidecar,
   including its camera metadata, keywords or location. Report unsupported and
   clipped values. Refuse to flatten repeated, masked or adaptive operations
   when a single global setting cannot describe the result.
3. Test numeric round trips and unsupported-field reports on synthetic XMP.
   Compare a neutral ramp, skin tones and saturated patches rendered in both
   applications before claiming visual equivalence. For a fixed color look
   today, use a standard-domain `.cube` LUT.
