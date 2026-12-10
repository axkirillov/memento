APP := dist/Memento.app

.PHONY: app
app:
	cargo build --release --locked --target-dir target
	install -d "$(APP)/Contents/MacOS"
	install -m 755 target/release/memento "$(APP)/Contents/MacOS/memento"
	install -m 644 packaging/Info.plist "$(APP)/Contents/Info.plist"
	codesign --force --sign - "$(APP)"
