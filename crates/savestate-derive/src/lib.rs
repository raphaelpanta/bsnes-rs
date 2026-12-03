//! `#[derive(Serializable)]`: visits every field in declaration order through
//! `savestate::Serializable::serialize`. Fields marked `#[savestate(skip)]` are not visited
//! (they keep their current value when a state is loaded); `#[savestate(with = "func")]`
//! serializes a field through `func(&mut field, &mut Serializer)`.
//!
//! Enums are stored as a `u32` variant index followed by the variant's fields. When a state
//! selects a different variant than the current one, the variant is constructed with
//! `Default::default()` fields and then filled in.

use proc_macro::TokenStream;
use proc_macro2::TokenStream as TokenStream2;
use quote::{format_ident, quote};
use syn::{parse_macro_input, Data, DeriveInput, Fields, GenericParam};

fn skipped(attrs: &[syn::Attribute]) -> bool {
    let mut skip = false;
    for a in attrs {
        if a.path().is_ident("savestate") {
            let _ = a.parse_nested_meta(|m| {
                if m.path.is_ident("skip") {
                    skip = true;
                }
                Ok(())
            });
        }
    }
    skip
}

/// `#[savestate(with = "path::to::fn")]`: serialize the field with `fn(&mut T, &mut Serializer)`.
fn with_fn(attrs: &[syn::Attribute]) -> Option<syn::Path> {
    let mut out = None;
    for a in attrs {
        if a.path().is_ident("savestate") {
            let _ = a.parse_nested_meta(|m| {
                if m.path.is_ident("with") {
                    let lit: syn::LitStr = m.value()?.parse()?;
                    out = Some(lit.parse::<syn::Path>()?);
                }
                Ok(())
            });
        }
    }
    out
}

#[proc_macro_derive(Serializable, attributes(savestate))]
pub fn derive(input: TokenStream) -> TokenStream {
    let mut input = parse_macro_input!(input as DeriveInput);
    for p in input.generics.params.iter_mut() {
        if let GenericParam::Type(t) = p {
            t.bounds.push(syn::parse_quote!(::savestate::Serializable));
        }
    }
    let name = &input.ident;
    let (impl_g, ty_g, where_c) = input.generics.split_for_impl();
    let body: TokenStream2 = match &input.data {
        Data::Struct(st) => {
            let mut out = TokenStream2::new();
            for (i, f) in st.fields.iter().enumerate() {
                if skipped(&f.attrs) {
                    continue;
                }
                let member = match &f.ident {
                    Some(id) => quote!(#id),
                    None => {
                        let idx = syn::Index::from(i);
                        quote!(#idx)
                    }
                };
                match with_fn(&f.attrs) {
                    Some(func) => out.extend(quote!(#func(&mut self.#member, s);)),
                    None => out.extend(quote!(::savestate::Serializable::serialize(&mut self.#member, s);)),
                }
            }
            out
        }
        Data::Enum(en) => {
            let mut tag_arms = TokenStream2::new();
            let mut ctor_arms = TokenStream2::new();
            let mut field_arms = TokenStream2::new();
            for (vi, v) in en.variants.iter().enumerate() {
                let vi = vi as u32;
                let vname = &v.ident;
                match &v.fields {
                    Fields::Unit => {
                        tag_arms.extend(quote!(#name::#vname => #vi,));
                        ctor_arms.extend(quote!(#vi => #name::#vname,));
                        field_arms.extend(quote!(#name::#vname => {},));
                    }
                    Fields::Unnamed(fs) => {
                        let binds: Vec<_> = (0..fs.unnamed.len()).map(|i| format_ident!("f{}", i)).collect();
                        let defaults = fs.unnamed.iter().map(|_| quote!(::core::default::Default::default()));
                        tag_arms.extend(quote!(#name::#vname(..) => #vi,));
                        ctor_arms.extend(quote!(#vi => #name::#vname(#(#defaults),*),));
                        let visits = fs.unnamed.iter().zip(&binds).filter(|(f, _)| !skipped(&f.attrs)).map(|(_, b)| {
                            quote!(::savestate::Serializable::serialize(#b, s);)
                        });
                        field_arms.extend(quote!(#name::#vname(#(#binds),*) => { #(#visits)* },));
                    }
                    Fields::Named(fs) => {
                        let ids: Vec<_> = fs.named.iter().map(|f| f.ident.clone().unwrap()).collect();
                        tag_arms.extend(quote!(#name::#vname { .. } => #vi,));
                        ctor_arms.extend(quote!(#vi => #name::#vname { #(#ids: ::core::default::Default::default()),* },));
                        let visits = fs.named.iter().filter(|f| !skipped(&f.attrs)).map(|f| {
                            let id = f.ident.as_ref().unwrap();
                            quote!(::savestate::Serializable::serialize(#id, s);)
                        });
                        field_arms.extend(quote!(#name::#vname { #(#ids),* } => { #(#visits)* },));
                    }
                }
            }
            quote! {
                #[allow(unused_variables)]
                {
                    let current: u32 = match self { #tag_arms };
                    let mut tag = current;
                    ::savestate::Serializable::serialize(&mut tag, s);
                    if s.loading() && tag != current {
                        *self = match tag {
                            #ctor_arms
                            _ => {
                                s.fail(concat!("save state contains an invalid ", stringify!(#name)));
                                return;
                            }
                        };
                    }
                    match self { #field_arms }
                }
            }
        }
        Data::Union(_) => {
            return syn::Error::new_spanned(&input.ident, "Serializable cannot be derived for unions")
                .to_compile_error()
                .into()
        }
    };
    quote! {
        impl #impl_g ::savestate::Serializable for #name #ty_g #where_c {
            #[allow(unused_variables)]
            fn serialize(&mut self, s: &mut ::savestate::Serializer) {
                #body
            }
        }
    }
    .into()
}
