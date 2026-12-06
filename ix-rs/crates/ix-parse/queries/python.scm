; Ported mechanically from Ix core-ingestion src/queries.ts
; (PYTHON_QUERIES -- Apache-2.0, Copyright 2026 Ix Infrastructure Inc.)
; Extraction: tools/extract_queries.py -- do not hand-edit; re-run the tool.
; Upstream commit: 80c278e194a457a9c6730fe9d895f4c8f8fa4591


(class_definition
  name: (identifier) @name) @definition.class

(function_definition
  name: (identifier) @name) @definition.function

(import_statement
  name: (dotted_name) @import.source) @import

; import a.b as m — the module is a.b, bound locally as m (m.f() -> a/b.py::f)
(import_statement
  name: (aliased_import
    name: (dotted_name) @import.source
    alias: (identifier) @import.alias)) @import

(import_from_statement
  module_name: (dotted_name) @import.source) @import

(import_from_statement
  module_name: (relative_import) @import.source) @import

; from . import utils / from .models import User — capture imported symbol names (relative imports)
(import_from_statement
  module_name: (relative_import) @import.module
  name: (dotted_name (identifier) @import.name)) @import.names

(import_from_statement
  module_name: (relative_import) @import.module
  name: (aliased_import
    name: (dotted_name (identifier) @import.name)
    alias: (identifier) @import.local)) @import.names

; from module import Class — capture imported symbol names (absolute imports)
; e.g. from sqlalchemy.sql.schema import Column → import.name = Column
(import_from_statement
  module_name: (dotted_name) @import.module
  name: (dotted_name (identifier) @import.name)) @import.names

(import_from_statement
  module_name: (dotted_name) @import.module
  name: (aliased_import
    name: (dotted_name (identifier) @import.name)
    alias: (identifier) @import.local)) @import.names

(call
  function: (identifier) @call.name) @call

(call
  function: (attribute
    attribute: (identifier) @call.name)) @call

; Attribute calls with object captured as qualifier so Tier-1b resolution can use
; class/module name to break ties (e.g. Session.execute → resolves to Session in
; the importing file).  Emitted alongside the bare-name pattern above so that
; bare-name global fallback still fires when qualifier resolution fails.
(call
  function: (attribute
    object: (identifier) @_qualifier
    attribute: (identifier) @call.name)) @call

; super().method() and super(Cls, self).method(). Capture super as the
; qualifier so index.ts can substitute the enclosing class's base.
(call
  function: (attribute
    object: (call
      function: (identifier) @_qualifier
      (#eq? @_qualifier "super"))
    attribute: (identifier) @call.name)) @call

; Django ORM manager pattern: Model.objects.method(...)
; Unwinds the intermediate accessor (objects/related_manager/etc.) and captures
; the model class as qualifier, e.g. User.objects.filter(...) → CALLS User.filter.
; This creates cross-file edges between view/form code and model definitions.
(call
  function: (attribute
    object: (attribute
      object: (identifier) @_qualifier
      attribute: (identifier))
    attribute: (identifier) @call.name)) @call

; Chained call pattern: qualifier.method1(...).method2(...)
; Propagates the qualifier from the inner call to the outer, e.g.
; User.filter(...).order_by(...) → CALLS User.order_by.
(call
  function: (attribute
    object: (call
      function: (attribute
        object: (identifier) @_qualifier
        attribute: (identifier)))
    attribute: (identifier) @call.name)) @call

; Heritage queries - Python class inheritance: a bare or dotted base
; (Base, nn.Module, a.b.Base). Only direct children of the base list match, so
; keyword arguments (metaclass=Meta, total=False) and *bases never do.
(class_definition
  name: (identifier) @heritage.class
  superclasses: (argument_list
    [(identifier) (attribute)] @heritage.extends)) @heritage

; A generic base (Generic[T], Box[int], mod.Base[T]) extends the subscripted name.
(class_definition
  name: (identifier) @heritage.class
  superclasses: (argument_list
    (subscript
      value: [(identifier) (attribute)] @heritage.extends))) @heritage

; Type references — captures types used in type annotations / hints
(typed_parameter type: (type (identifier) @reference.type))
(typed_default_parameter type: (type (identifier) @reference.type))

; Class/function references passed as keyword argument values
; e.g. LoginView.as_view(authentication_form=AdminAuthenticationForm, ...)
; Emits a CALLS edge from the enclosing function to the referenced identifier.
(call
  arguments: (argument_list
    (keyword_argument
      value: (identifier) @call.name)))

; Typed parameters: capture name + type together so qualifier substitution can
; map a local variable name to its declared class (e.g. query: Query → 'query' → 'Query').
(function_definition
  parameters: (parameters
    (typed_parameter
      (identifier) @_typed_param_name
      type: (type (identifier) @_typed_param_type)))) @_typed_param_scope

(function_definition
  parameters: (parameters
    (typed_default_parameter
      (identifier) @_typed_param_name
      type: (type (identifier) @_typed_param_type)))) @_typed_param_scope

; Assignment tracking: x = SomeClass() or x = SomeClass(args)
; Maps local variable name → constructor type for untyped-parameter qualifier substitution.
; Only PascalCase RHS names are tracked in TypeScript (constructor convention).
(function_definition
  body: (block
    (expression_statement
      (assignment
        left: (identifier) @_assign_lhs
        right: (call
          function: (identifier) @_assign_rhs_type))))) @_assign_scope

; Assignment tracking: x = Model.objects.method()
; Captures the outermost identifier (model class) for ORM manager patterns.
(function_definition
  body: (block
    (expression_statement
      (assignment
        left: (identifier) @_assign_lhs
        right: (call
          function: (attribute
            object: (attribute
              object: (identifier) @_assign_rhs_type
              attribute: (identifier))
            attribute: (identifier))))))) @_assign_scope

; Assignment tracking: x = module.Class (direct attribute reference, no call)
; Handles variable aliasing like: engineclass = base.Engine
; Combined with direct-call resolution in index.ts, this lets engineclass(...) → Engine(...)
(function_definition
  body: (block
    (expression_statement
      (assignment
        left: (identifier) @_assign_lhs
        right: (attribute
          attribute: (identifier) @_assign_rhs_type))))) @_assign_scope
