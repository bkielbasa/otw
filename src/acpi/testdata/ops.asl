/*
 * The AML interpreter's own tests (compiled with `iasl ops.asl` into
 * ops.aml): each method exercises some operators the way firmware uses
 * them, and returns what the test checks.
 */
DefinitionBlock ("", "SSDT", 2, "OTW", "OPS", 0x00000001)
{
    Name (INTV, 0x10)
    Name (STRV, "abc")
    Name (BUFV, Buffer (0x04) { 0x01, 0x02, 0x03, 0x04 })
    Name (PKGV, Package (0x03) { 0x0A, "two", Package (0x02) { 0x03, 0x04 } })
    Name (CNT, Zero)
    CreateWordField (BUFV, One, BWRD)
    CreateBitField (BUFV, 0x18, BBIT)

    /* Arithmetic and logic: ((7 + 5) * 3 - 6) / 4 = 7 rem 2; shifts, masks. */
    Method (ARIT, 0, NotSerialized)
    {
        Local0 = (((0x07 + 0x05) * 0x03) - 0x06)
        Divide (Local0, 0x04, Local1, Local2)
        Local3 = ((Local2 << 0x04) | Local1)
        Local3 ^= 0x0100
        Local4 = (Local3 % 0x64)
        If (((Local2 == 0x07) && (Local1 == 0x02)))
        {
            If (!(Local3 != 0x0172))
            {
                Return ((Local4 + (FindSetLeftBit (0x80) * 0x03E8)))
            }
        }

        Return (Ones)
    }

    /* While, Break, Continue: the odd numbers below 10, added. */
    Method (LOOP, 0, NotSerialized)
    {
        Local0 = Zero
        Local1 = Zero
        While (One)
        {
            Local0++
            If ((Local0 >= 0x0A))
            {
                Break
            }

            If (!(Local0 & One))
            {
                Continue
            }

            Local1 += Local0
        }

        Return (Local1)
    }

    /* Method calls with arguments, recursion: 5! */
    Method (FACT, 1, NotSerialized)
    {
        If ((Arg0 <= One))
        {
            Return (One)
        }

        Return ((Arg0 * FACT ((Arg0 - One))))
    }

    /* Strings: concatenation, hex conversion, Mid, SizeOf, comparison. */
    Method (STRS, 0, NotSerialized)
    {
        Local0 = Concatenate (STRV, "def")
        Local1 = Mid (Local0, 0x02, 0x03)
        If ((Local1 == "cde"))
        {
            Return (Concatenate (ToHexString (0x2A), SizeOf (Local0)))
        }

        Return ("wrong")
    }

    /* Buffers and their fields. */
    Method (BUFS, 0, NotSerialized)
    {
        BWRD = 0xBBAA
        BBIT = One
        Local0 = DerefOf (BUFV [0x03])
        Return (((Local0 << 0x10) | BWRD))
    }

    /* Packages: Index, DerefOf, nested, writes through a reference. */
    Method (PKGS, 0, NotSerialized)
    {
        Local0 = DerefOf (DerefOf (PKGV [0x02]) [One])
        PKGV [Zero] = 0x14
        Local1 = DerefOf (PKGV [Zero])
        Local2 = Match (Package (0x04) { 0x05, 0x0A, 0x0F, 0x14 }, MGE, 0x0B, MTR, Zero, Zero)
        Return ((((Local0 * 0x0100) + Local1) + (Local2 * 0x00010000)))
    }

    /* A reference passed to a method that stores through it. */
    Method (SETR, 1, NotSerialized)
    {
        Arg0 = 0x63
    }

    Method (REFS, 0, NotSerialized)
    {
        SETR (RefOf (CNT))
        Local0 = CNT
        CNT = Zero
        Return (Local0)
    }

    /* Names made in a method are gone when it returns. */
    Method (TEMP, 0, NotSerialized)
    {
        Name (TMPV, 0x05)
        TMPV += 0x02
        Return (TMPV)
    }

    /* ObjectType, CondRefOf, ToInteger, ToBuffer, ToString. */
    Method (TYPS, 0, NotSerialized)
    {
        Local0 = ((ObjectType (INTV) * 0x0100) + ObjectType (PKGV))
        If (CondRefOf (\NOPE))
        {
            Return (Zero)
        }

        If (!CondRefOf (\INTV, Local1))
        {
            Return (Zero)
        }

        Local2 = ToInteger ("0x20")
        Local3 = ToInteger ("15")
        Local4 = ToString (Buffer (0x05) { 0x68, 0x69, 0x00, 0x71, 0x72 }, Ones)
        If ((Local4 != "hi"))
        {
            Return (Zero)
        }

        Return (((Local0 + (Local2 * 0x00010000)) + (Local3 * 0x01000000)))
    }

    /* An I/O port field: written and read back through the host. */
    OperationRegion (PORT, SystemIO, 0x0400, 0x04)
    Field (PORT, ByteAcc, NoLock, Preserve)
    {
        PRT0,   8,
        PRT1,   4,
        PRT2,   4,
        PRTW,   16
    }

    Method (PRTS, 0, NotSerialized)
    {
        PRT0 = 0x12
        PRT2 = 0x0F
        PRT1 = 0x03
        PRTW = 0xBEEF
        Return (((PRT0 << 0x08) | (PRT2 << 0x04) | PRT1))
    }

    /* An index/data register pair. */
    OperationRegion (IDXR, SystemIO, 0x0500, 0x02)
    Field (IDXR, ByteAcc, NoLock, Preserve)
    {
        INDX,   8,
        DATA,   8
    }

    IndexField (INDX, DATA, ByteAcc, NoLock, Preserve)
    {
        Offset (0x10),
        IDX0,   8,
        IDX1,   8
    }

    Method (IDXM, 0, NotSerialized)
    {
        IDX1 = 0x77
        Return (IDX0)
    }
}
