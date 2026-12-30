//! Validate a user-supplied pack in an isolated temporary library.
use lumo_core::store::Root;
use lumo_imaging::hud::{pack, Hud, Layer, Layout};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args_os().nth(1).ok_or("Pass a .lumopack path")?;
    let dir = tempfile::tempdir()?;
    let root = Root::new(dir.path());
    let input = pack::import(&root, path.as_ref())?;
    assert_eq!(pack::catalog(&root)?, std::slice::from_ref(&input));
    let mut hud = Hud::new([""; 3]);
    hud.layout = Layout::Stickers;
    for asset in &input.assets {
        hud.stickers = vec![pack::Sticker::new(&input, asset)];
        let image = hud.render_layer_in(Some(&root), Layer::Sticker(0), (1080, 1440))?;
        println!("{} × {}  {}", image.width(), image.height(), asset.name);
    }
    println!("{} · {} PNG", input.name, input.assets.len());
    Ok(())
}
