# cpp-anymessage-static

Role: reproduces a limitation that is still open.

Backs: [K126](../../../srpc-book.md#k126), an `AnyMessage` name registered from a static initializer is gone when
`main` starts.

Files: `am_static.cc` (the registration at file scope; is the name empty in `main`?), `am_readback.cc` (the
name's length read back inside the static initializer and in `main`), `am_static_pack.cc` (`AnyMessage::pack`
in `main`), `reg_static.cc` (control: `SerializableRegistry::reg` from a static initializer), `run.sh`,
`current.log`. Each program is linked twice: normally (the program's object ahead of `libsrpc.a`) and with
`srpc.any_message.cppm.o`, extracted from `libsrpc.a`, ahead of the program's object (`*_libfirst`).

Result on this tree: as in K126. Registration returned 0; the name was 17 bytes long inside the static
initializer and empty in `main`; `pack` threw `AnyException` ("verify failed at ... srpc.any_message.cppm,
line 3237") and the process ended with status 134. Linked with the module object first, the name survived (17
and 17) and `pack` worked. The numeric registry's static registration survived in both link orders.
