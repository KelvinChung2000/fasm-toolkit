"""Sphinx configuration for fasm-toolkit documentation."""

project = "fasm-toolkit"
copyright = "2026, Kelvin Chung"
author = "Kelvin Chung"

extensions = [
    "myst_parser",
    "sphinx.ext.autodoc",
    "sphinx.ext.napoleon",
    "sphinx.ext.viewcode",
    "sphinx.ext.intersphinx",
    "sphinx.ext.doctest",
]

autodoc_member_order = "bysource"
napoleon_numpy_docstring = True
myst_enable_extensions = ["colon_fence", "fieldlist"]

exclude_patterns = ["_build"]

html_theme = "sphinx_rtd_theme"
html_logo = "_static/logo.svg"
html_favicon = "_static/logo.svg"

intersphinx_mapping = {
    "python": ("https://docs.python.org/3", None),
}
