; Ported mechanically from Ix core-ingestion src/queries.ts
; (RUST_QUERIES -- Apache-2.0, Copyright 2026 Ix Infrastructure Inc.)
; Extraction: tools/extract_queries.py -- do not hand-edit; re-run the tool.
; Upstream commit: 80c278e194a457a9c6730fe9d895f4c8f8fa4591


; Functions & Items
(function_item name: (identifier) @name) @definition.function
(struct_item name: (type_identifier) @name) @definition.struct
(enum_item name: (type_identifier) @name) @definition.enum
(trait_item name: (type_identifier) @name) @definition.trait
(impl_item type: (type_identifier) @name !trait) @definition.impl
(impl_item type: (generic_type type: (type_identifier) @name) !trait) @definition.impl
(mod_item name: (identifier) @name) @definition.module

; Type aliases, const, static, macros
(type_item name: (type_identifier) @name) @definition.type
(const_item name: (identifier) @name) @definition.const
(static_item name: (identifier) @name) @definition.static
(macro_definition name: (identifier) @name) @definition.macro

; Use statements
(use_declaration argument: (_) @import.source) @import

; Calls
(call_expression function: (identifier) @call.name) @call
(call_expression function: (field_expression field: (field_identifier) @call.name)) @call
(call_expression function: (scoped_identifier
  path: (identifier) @_qualifier
  name: (identifier) @call.name)) @call
; A call spelled with a longer path: crate::stats::report()
(call_expression function: (scoped_identifier
  path: (scoped_identifier) @_qualifier
  name: (identifier) @call.name)) @call
(call_expression function: (generic_function function: (identifier) @call.name)) @call

; Struct literal construction: User { name: value }
(struct_expression name: (type_identifier) @call.name) @call

; Type references — captures types used in field/param/return-type positions
(field_declaration type: (type_identifier) @reference.type)
(parameter pattern: (_) type: (type_identifier) @reference.type)
(function_item return_type: (type_identifier) @reference.type)

; Wrapped type references — &Type, &mut Type
(field_declaration type: (reference_type (type_identifier) @reference.type))
(parameter pattern: (_) type: (reference_type (type_identifier) @reference.type))
(function_item return_type: (reference_type (type_identifier) @reference.type))

; Generic wrapper types — Box<Type>, Arc<Type>, Vec<Type>, Option<Type>, Result<Type,_>, etc.
; Capture the type argument (inner type), not the wrapper name.
(field_declaration type: (generic_type type_arguments: (type_arguments (type_identifier) @reference.type)))
(parameter pattern: (_) type: (generic_type type_arguments: (type_arguments (type_identifier) @reference.type)))
(function_item return_type: (generic_type type_arguments: (type_arguments (type_identifier) @reference.type)))

; impl Trait in parameter / return positions
(parameter pattern: (_) type: (abstract_type (type_identifier) @reference.type))
(function_item return_type: (abstract_type (type_identifier) @reference.type))

; dyn Trait — trait objects (direct: fn foo(x: dyn Trait) or field: x: dyn Trait)
(field_declaration type: (dynamic_type (type_identifier) @reference.type))
(parameter pattern: (_) type: (dynamic_type (type_identifier) @reference.type))
(function_item return_type: (dynamic_type (type_identifier) @reference.type))

; dyn Trait nested inside generic wrapper — Box<dyn Trait>, Arc<dyn Trait>, etc.
(field_declaration type: (generic_type type_arguments: (type_arguments (dynamic_type (type_identifier) @reference.type))))
(parameter pattern: (_) type: (generic_type type_arguments: (type_arguments (dynamic_type (type_identifier) @reference.type))))
(function_item return_type: (generic_type type_arguments: (type_arguments (dynamic_type (type_identifier) @reference.type))))

; Heritage (trait implementation) — all combinations of concrete/generic trait × concrete/generic type
(impl_item trait: (type_identifier) @heritage.trait type: (type_identifier) @heritage.class) @heritage
(impl_item trait: (generic_type type: (type_identifier) @heritage.trait) type: (type_identifier) @heritage.class) @heritage
(impl_item trait: (type_identifier) @heritage.trait type: (generic_type type: (type_identifier) @heritage.class)) @heritage
(impl_item trait: (generic_type type: (type_identifier) @heritage.trait) type: (generic_type type: (type_identifier) @heritage.class)) @heritage
