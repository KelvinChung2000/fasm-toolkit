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
   :members: Design, Header, Instance, Net, Pin, Pip, parse_design, parse_design_file

.. autofunction:: fasm_toolkit.compile_design

.. autofunction:: fasm_toolkit.lift_design

.. autofunction:: fasm_toolkit.occupy

.. autoclass:: fasm_toolkit.Occupancy
   :members:

.. autofunction:: fasm_toolkit.find_routes

.. autoclass:: fasm_toolkit.DesignError

.. autoclass:: fasm_toolkit.Diagnostic
   :members:
```

## Devices

```{eval-rst}
.. automodule:: fasm_toolkit.device
   :members:

.. autoclass:: fasm_toolkit.prjxray.PrjxrayDevice
   :members: load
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
