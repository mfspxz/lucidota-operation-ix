; Ported mechanically from Ix core-ingestion src/queries.ts
; (TYPESCRIPT_QUERIES -- Apache-2.0, Copyright 2026 Ix Infrastructure Inc.)
; Extraction: tools/extract_queries.py -- do not hand-edit; re-run the tool.
; Upstream commit: 80c278e194a457a9c6730fe9d895f4c8f8fa4591


(class_declaration
  name: (type_identifier) @name) @definition.class

(abstract_class_declaration
  name: (type_identifier) @name) @definition.class

(interface_declaration
  name: (type_identifier) @name) @definition.interface

; Type aliases and enums are often a TypeScript codebase's central vocabulary.
(type_alias_declaration
  name: (type_identifier) @name) @definition.type

(enum_declaration
  name: (identifier) @name) @definition.enum

; namespace NS { ... }
(internal_module
  name: (identifier) @name) @definition.namespace

(abstract_method_signature
  name: (property_identifier) @name) @definition.method

; A class field holding a function is a method in all but syntax: draw = () => ...
(public_field_definition
  name: (property_identifier) @name
  value: [(arrow_function) (function_expression)]) @definition.method

; Overload signatures: `function f(a: string): string;` above the implementation.
(function_signature
  name: (identifier) @name) @definition.function

(function_declaration
  name: (identifier) @name) @definition.function

(method_definition
  name: (property_identifier) @name) @definition.method

(lexical_declaration
  (variable_declarator
    name: (identifier) @name
    value: (arrow_function))) @definition.function

(lexical_declaration
  (variable_declarator
    name: (identifier) @name
    value: (function_expression))) @definition.function

(export_statement
  declaration: (lexical_declaration
    (variable_declarator
      name: (identifier) @name
      value: (arrow_function)))) @definition.function

(export_statement
  declaration: (lexical_declaration
    (variable_declarator
      name: (identifier) @name
      value: (function_expression)))) @definition.function

; Module-level constants (Ix#679). Anchored under (program ...) so the 5,085
; const declarations in ix-cli/src stay out and the 259 module-scope ones come
; in: a blanket variable_declarator rule multiplies a package's entity count
; ~20x with function-local bindings, which costs every ranking and every bundle
; budget. The literal "const" keeps `let` out — mutable module state is not
; the thing an agent searches for by name.
;
; Export is deliberately not required: BUDGETS in commands/context.ts is
; module-scope and unexported, and an export-only rule would still miss it.
; Destructuring patterns do not match either — `name: (identifier)` skips
; `const { a, b } = obj`, which binds no single name worth indexing.
;
; The value is captured so index.ts can drop the arrow-function and
; function-expression cases, which the four rules above have already claimed as
; definition.function. Without that, an exported arrow function arrives twice.
(program
  (lexical_declaration
    "const"
    (variable_declarator
      name: (identifier) @name
      value: (_) @const.value)) @definition.const)

(program
  (export_statement
    declaration: (lexical_declaration
      "const"
      (variable_declarator
        name: (identifier) @name
        value: (_) @const.value))) @definition.const)

(import_statement
  source: (string) @import.source) @import

; Re-export statements: export { X } from './y'
(export_statement
  source: (string) @import.source) @import

; Dynamic import with string literal: import('./foo') or await import('./foo')
(call_expression
  function: (import)
  arguments: (arguments (string) @import.source)) @import

(call_expression
  function: (identifier) @call.name) @call

(call_expression
  function: (member_expression
    property: (property_identifier) @call.name)) @call

; this.method() — capture this as qualifier so index.ts can substitute the enclosing class.
; Analogous to Python's self/cls substitution.
(call_expression
  function: (member_expression
    object: (this) @_qualifier
    property: (property_identifier) @call.name)) @call

; super.method(). Capture super as the qualifier so index.ts can substitute
; the enclosing class's base.
(call_expression
  function: (member_expression
    object: (super) @_qualifier
    property: (property_identifier) @call.name)) @call

; Constructor calls: new Foo()
(new_expression
  constructor: (identifier) @call.name) @call

; Heritage queries - class extends, plain or abstract, a bare name or ns.Base
(class_declaration
  name: (type_identifier) @heritage.class
  (class_heritage
    (extends_clause
      value: [(identifier) (member_expression)] @heritage.extends))) @heritage

(abstract_class_declaration
  name: (type_identifier) @heritage.class
  (class_heritage
    (extends_clause
      value: [(identifier) (member_expression)] @heritage.extends))) @heritage

; Heritage queries - class implements interface, each of a list: a bare name,
; ns.I, or a generic I<T> / ns.I<T> by its name (never a type argument).
(abstract_class_declaration
  name: (type_identifier) @heritage.class
  (class_heritage
    (implements_clause
      [(type_identifier) (nested_type_identifier)] @heritage.implements))) @heritage.impl

(abstract_class_declaration
  name: (type_identifier) @heritage.class
  (class_heritage
    (implements_clause
      (generic_type
        name: [(type_identifier) (nested_type_identifier)] @heritage.implements)))) @heritage.impl

(class_declaration
  name: (type_identifier) @heritage.class
  (class_heritage
    (implements_clause
      [(type_identifier) (nested_type_identifier)] @heritage.implements))) @heritage.impl

(class_declaration
  name: (type_identifier) @heritage.class
  (class_heritage
    (implements_clause
      (generic_type
        name: [(type_identifier) (nested_type_identifier)] @heritage.implements)))) @heritage.impl

; Heritage queries - interface extends interface, the same name forms
(interface_declaration
  name: (type_identifier) @heritage.class
  (extends_type_clause
    [(type_identifier) (nested_type_identifier)] @heritage.extends)) @heritage

(interface_declaration
  name: (type_identifier) @heritage.class
  (extends_type_clause
    (generic_type
      name: [(type_identifier) (nested_type_identifier)] @heritage.extends))) @heritage

; Type references — captures types used in annotations/parameters/return types,
; and inside the type forms they compose: Promise<Foo>, Foo[], Foo | null,
; Foo & Bar, `x as Foo`, `extends Base<Foo>`, `type T = Foo`. Duplicates
; per enclosing definition are dropped in index.ts.
(type_annotation (type_identifier) @reference.type)
(generic_type name: (type_identifier) @reference.type)
(type_arguments (type_identifier) @reference.type)
(array_type (type_identifier) @reference.type)
(union_type (type_identifier) @reference.type)
(intersection_type (type_identifier) @reference.type)
(as_expression (type_identifier) @reference.type)
(type_alias_declaration value: (type_identifier) @reference.type)
