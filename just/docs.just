# Build the book, validate navigation, links and anchors, and assemble the site
# in docs/site: the book under docs/; the installer, the OST (docs/src/ost) and
# site-root files at the root.
[group('docs')]
docs-build:
    cd docs && mdbook build
    uv run --locked python -m tools.docs.check_book
    rm -rf docs/site
    cp -R docs/site-root docs/site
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
