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
   :members: parse_fasm_string, parse_fasm_filename
```

`parse_string` and `parse_file` are shorter names for the same two functions.

## Writing

```{eval-rst}
.. automodule:: fasm_toolkit.emit
   :members:
```

## Merging

```{eval-rst}
.. automodule:: fasm_toolkit.output
   :members:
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
