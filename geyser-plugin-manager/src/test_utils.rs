use {
    crate::geyser_plugin_manager::LoadedGeyserPlugin,
    agave_geyser_plugin_interface::geyser_plugin_interface::GeyserPlugin,
    libloading::Library,
};

pub(crate) fn dummy_plugin_and_library<P: GeyserPlugin>(
    plugin: P,
    config_path: &'static str,
) -> (LoadedGeyserPlugin, &'static str) {
    #[cfg(unix)]
    let library = libloading::os::unix::Library::this();
    #[cfg(windows)]
    let library = libloading::os::windows::Library::this().unwrap();
    (
        LoadedGeyserPlugin::new(Library::from(library), Box::new(plugin), None),
        config_path,
    )
}
