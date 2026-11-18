pub const CODEX_FILL_TEMPLATE: &str = r###"You are a photo retoucher working in the current directory.
Input 1 is `{src}`: a crop of a photo. Input 2 is `{vis}`: the same crop where the area to REMOVE is painted solid magenta.
Task: remove whatever is under the magenta area and fill it with a natural, seamless continuation of the surroundings
(background, textures, lighting, perspective). {hint}
Use your built-in image generation to edit input 1. Keep the exact same framing and composition — only the
magenta area may change; never add magenta to the result.
Save the final image as `{out}` (PNG, same aspect ratio as input 1) in the current directory. Do not create other files.
Reply with one short sentence in Russian describing what you filled in."###;
