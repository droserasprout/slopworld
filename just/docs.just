# Build the book, validate navigation, links and anchors, and assemble the site
# in docs/site: the landing page (site/, with its demo) at the root, the book
# under docs/, the installer and the OST (docs/src/ost).
[group('docs')]
docs-build: client-demo
    cd docs && mdbook build
    uv run --locked python -m tools.docs.check_book
    uv run --locked python -m tools.docs.previews
    rm -rf docs/site
    cp -R site docs/site
    uv run --locked python -m tools.docs.landing
    cp -R docs/book docs/site/docs
    mv docs/site/docs/ost docs/site/ost
    cp docs/book/404.html docs/site/404.html
    cp tools/host/release_installer.py docs/site/install.py

# Serve the book
[group('docs')]
docs-serve:
    cd docs && mdbook serve

# Validate book navigation, links and anchors
[group('docs')]
docs-check:
    uv run --locked python -m tools.docs.check_book

# Check that the settings-file reference names every config.toml key
[group('docs')]
docs-check-config:
    uv run --locked python -m tools.docs.config_docs

# Convert book PNGs to JPEG copies, preserving originals
[group('docs')]
docs-images quality='15':
    uv run --locked python -m tools.docs.compress_images --quality {{ quote(quality) }}
