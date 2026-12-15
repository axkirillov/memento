mod catalog;
mod chat;
mod commit;
mod editor;
mod links;
mod palette;
mod plugins;
mod selection;
mod shell_path;
mod viewer;

fn main() {
    shell_path::adopt();
    viewer::run();
}
