APP := dist/Memento.app

.PHONY: app
app:
	cargo build --release --locked --workspace --target-dir target
	install -d "$(APP)/Contents/MacOS"
	install -m 755 target/release/memento "$(APP)/Contents/MacOS/memento"
	install -m 644 packaging/Info.plist "$(APP)/Contents/Info.plist"
	install -d "$(APP)/Contents/Resources/plugins/agent"
	install -m 755 target/release/memento-agent "$(APP)/Contents/Resources/plugins/agent/memento-agent"
	install -m 644 plugins/agent/plugin.json "$(APP)/Contents/Resources/plugins/agent/plugin.json"
	codesign --force --sign - "$(APP)/Contents/Resources/plugins/agent/memento-agent"
	codesign --force --sign - "$(APP)"
