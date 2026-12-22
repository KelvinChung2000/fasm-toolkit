# API reference

## Files

```{eval-rst}
.. automodule:: fasm_toolkit.file
   :members:
```

## Lines

```{eval-rst}
.. automodule:: fasm_toolkit.model
   :members:
```

## Parsing

```{eval-rst}
.. automodule:: fasm_toolkit.parser
   :members: parse_string, parse_file
```

## Merging

```{eval-rst}
.. autofunction:: fasm_toolkit.merge_features
```

## eDSL: generation

```{eval-rst}
.. automodule:: fasm_toolkit.dsl.builder
   :members: FasmBuilder, bits
```

## eDSL: editing

```{eval-rst}
.. automodule:: fasm_toolkit.dsl.query
   :members: edit, Editor, Selection
```

## FASM++

```{eval-rst}
.. automodule:: fasm_toolkit.design
   :members: Design, Version, Header, Instance, Setting, Number, Lut, Input, Not, And, Xor, Or, Net, NetStatement, Outpin, Inpin, Pin, Route, Hop, Link, WireName, WireStep, Through, Include, Included, Macro, Comment, Port, Placement, PortRef, AllCopies, Chain, PortSlice, Reserve, Region, load_design, parse_design, parse_design_file

.. autofunction:: fasm_toolkit.compile_design

.. autofunction:: fasm_toolkit.lift_design

.. autofunction:: fasm_toolkit.elaborate_design

.. autofunction:: fasm_toolkit.route_design

.. autofunction:: fasm_toolkit.upgrade_design

.. autofunction:: fasm_toolkit.occupy

.. autoclass:: fasm_toolkit.Occupancy
   :members:

.. autofunction:: fasm_toolkit.find_routes

.. autoclass:: fasm_toolkit.DesignError

.. autoclass:: fasm_toolkit.Diagnostic
   :members:

.. autoclass:: fasm_toolkit.Via
   :members:
```

## Macros

```{eval-rst}
.. automodule:: fasm_toolkit.macros
   :members:
```

## Devices

A device comes from a nextpnr-himbaechel chip database that has FASM names. No published
generator writes these names yet, and a chip database without them is rejected.

```{eval-rst}
.. autoclass:: fasm_toolkit.Device
   :members:

.. automodule:: fasm_toolkit.device
   :members:
```

## FASM names of a chip database

A generator calls `add_fasm_names` with the finished chip data and the names of its tiles,
PIPs and sites. Every PIP and every tile must have an entry. `site_settings` makes the
settings of a site from its features.

```{literalinclude} ../examples/03_add_fasm_names.py
```

```{eval-rst}
.. automodule:: fasm_toolkit.chipdb
   :members:
```

## Errors

```{eval-rst}
.. automodule:: fasm_toolkit.errors
   :members:
   :show-inheritance:
```

(moving-from-fasm)=
## The old `fasm` interface

```{eval-rst}
.. automodule:: fasm_toolkit.old_fasm
   :members: fasm_tuple_to_string, fasm_line_to_string, set_feature_to_str, set_feature_width, canonical_features, fasm_value_to_str
   :no-index:

.. automodule:: fasm_toolkit.old_fasm.model
   :members: SetFasmFeature, FasmLine
   :no-index:

.. automodule:: fasm_toolkit.old_fasm.parser
   :members:
   :no-index:

.. automodule:: fasm_toolkit.old_fasm.output
   :members:
   :no-index:
```
