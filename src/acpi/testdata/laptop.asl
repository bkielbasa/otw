/*
 * A laptop's DSDT, written for the AML interpreter's tests (compiled with
 * `iasl laptop.asl` into laptop.aml): what real laptops' firmware has, in
 * the shape it usually has it -- an embedded controller behind an LPC
 * bridge holding the battery, AC adapter, lid and brightness, its events
 * as _Qxx methods, a control-method power button on a GPE, an LCD panel
 * with _BCL/_BCM/_BQC, _PTS/_WAK writing to a debug port, and _INI asking
 * _OSI which Windows this is.
 */
DefinitionBlock ("", "DSDT", 2, "OTW", "LAPTOP", 0x00000001)
{
    OperationRegion (PRT0, SystemIO, 0x80, One)
    Field (PRT0, ByteAcc, NoLock, Preserve)
    {
        P80H,   8
    }

    Name (OSYS, Zero)
    Name (SSTV, Zero)
    Name (WAKN, Zero)

    Method (_PTS, 1, NotSerialized)
    {
        P80H = (Arg0 | 0x50)
    }

    Method (_WAK, 1, NotSerialized)
    {
        P80H = (Arg0 | 0xA0)
        WAKN++
        Return (Package (0x02) { Zero, Zero })
    }

    Name (_S0, Package (0x04) { Zero, Zero, Zero, Zero })
    Name (_S3, Package (0x04) { 0x05, 0x05, Zero, Zero })
    Name (_S4, Package (0x04) { 0x06, 0x06, Zero, Zero })
    Name (_S5, Package (0x04) { 0x07, 0x07, Zero, Zero })

    Scope (_SI)
    {
        Method (_SST, 1, NotSerialized)
        {
            SSTV = Arg0
        }
    }

    Scope (_SB)
    {
        Method (_INI, 0, NotSerialized)
        {
            If (CondRefOf (\_OSI))
            {
                If (_OSI ("Windows 2009"))
                {
                    OSYS = 0x07D9
                }
                If (_OSI ("Windows 2015"))
                {
                    OSYS = 0x07DF
                }
                If (_OSI ("Linux"))
                {
                    OSYS = One
                }
            }
        }

        Device (PWRB)
        {
            Name (_HID, EisaId ("PNP0C0C"))
        }

        Device (LID0)
        {
            Name (_HID, EisaId ("PNP0C0D"))
            Method (_LID, 0, NotSerialized)
            {
                Return (^^PCI0.LPCB.EC0.LIDS)
            }
        }

        Device (PCI0)
        {
            Name (_HID, EisaId ("PNP0A08"))
            Name (_CID, EisaId ("PNP0A03"))
            Name (_BBN, Zero)
            Device (LPCB)
            {
                Name (_ADR, 0x001F0000)
                OperationRegion (LPC0, PCI_Config, 0x40, 0x10)
                Field (LPC0, DWordAcc, NoLock, Preserve)
                {
                    PMBA,   32
                }

                Device (EC0)
                {
                    Name (_HID, EisaId ("PNP0C09"))
                    Name (_GPE, 0x17)
                    Name (_CRS, ResourceTemplate ()
                    {
                        IO (Decode16, 0x0062, 0x0062, 0x00, 0x01)
                        IO (Decode16, 0x0066, 0x0066, 0x00, 0x01)
                    })
                    Name (ECOK, Zero)
                    Method (_REG, 2, NotSerialized)
                    {
                        If ((Arg0 == 0x03))
                        {
                            ECOK = Arg1
                        }
                    }

                    OperationRegion (ERAM, EmbeddedControl, Zero, 0xFF)
                    Field (ERAM, ByteAcc, Lock, Preserve)
                    {
                        Offset (0x30),
                        LIDS,   1,
                        ADPT,   1,
                        BTPR,   1,
                            ,   5,
                        Offset (0x32),
                        BSTA,   8,
                        Offset (0x34),
                        BRAT,   16,
                        BREM,   16,
                        BVOL,   16,
                        BFCC,   16,
                        BDCC,   16,
                        BDVO,   16,
                        BCYC,   16,
                        Offset (0x50),
                        BRTL,   8
                    }

                    Method (_Q1A, 0, NotSerialized)
                    {
                        Notify (\_SB.LID0, 0x80)
                    }

                    Method (_Q20, 0, NotSerialized)
                    {
                        Notify (\_SB.AC, 0x80)
                        Notify (\_SB.BAT0, 0x80)
                    }

                    Method (_Q21, 0, NotSerialized)
                    {
                        Notify (\_SB.PCI0.GFX0.LCD0, 0x86)
                    }

                    Method (_Q22, 0, NotSerialized)
                    {
                        Notify (\_SB.PCI0.GFX0.LCD0, 0x87)
                    }
                }
            }

            Device (GFX0)
            {
                Name (_ADR, 0x00020000)
                Method (_DOS, 1, NotSerialized)
                {
                }

                Device (LCD0)
                {
                    Name (_ADR, 0x0400)
                    Name (BCLV, Package (0x0D)
                    {
                        0x50, 0x32, Zero, 0x0A, 0x14, 0x1E, 0x28, 0x32, 0x3C, 0x46, 0x50, 0x5A, 0x64
                    })
                    Method (_BCL, 0, NotSerialized)
                    {
                        Return (BCLV)
                    }

                    Method (_BCM, 1, NotSerialized)
                    {
                        ^^^LPCB.EC0.BRTL = ((Arg0 * 0xFF) / 0x64)
                    }

                    Method (_BQC, 0, NotSerialized)
                    {
                        Return ((((^^^LPCB.EC0.BRTL * 0x64) + 0x7F) / 0xFF))
                    }
                }
            }
        }

        Device (AC)
        {
            Name (_HID, "ACPI0003")
            Method (_PSR, 0, NotSerialized)
            {
                Return (^^PCI0.LPCB.EC0.ADPT)
            }
        }

        Device (BAT0)
        {
            Name (_HID, EisaId ("PNP0C0A"))
            Name (_UID, One)
            Method (_STA, 0, NotSerialized)
            {
                If (^^PCI0.LPCB.EC0.ECOK)
                {
                    If (^^PCI0.LPCB.EC0.BTPR)
                    {
                        Return (0x1F)
                    }
                }

                Return (0x0F)
            }

            Name (PBIF, Package (0x0D)
            {
                One, 0xFFFFFFFF, 0xFFFFFFFF, One, 0xFFFFFFFF, Zero, Zero, One, One,
                "OTW-LAPTOP", "0042", "LION", "OTW"
            })
            Method (_BIF, 0, NotSerialized)
            {
                PBIF [One] = ^^PCI0.LPCB.EC0.BDCC
                PBIF [0x02] = ^^PCI0.LPCB.EC0.BFCC
                PBIF [0x04] = ^^PCI0.LPCB.EC0.BDVO
                PBIF [0x05] = (DerefOf (PBIF [0x02]) / 0x0A)
                PBIF [0x06] = (DerefOf (PBIF [0x02]) / 0x14)
                Return (PBIF)
            }

            Name (PBST, Package (0x04) { Zero, 0xFFFFFFFF, 0xFFFFFFFF, 0xFFFFFFFF })
            Method (_BST, 0, NotSerialized)
            {
                Local0 = ^^PCI0.LPCB.EC0.BSTA
                PBST [Zero] = (Local0 & 0x07)
                Local1 = ^^PCI0.LPCB.EC0.BRAT
                If ((Local1 & 0x8000))
                {
                    Local1 = ((~Local1 + One) & 0xFFFF)
                }

                PBST [One] = Local1
                PBST [0x02] = ^^PCI0.LPCB.EC0.BREM
                PBST [0x03] = ^^PCI0.LPCB.EC0.BVOL
                Return (PBST)
            }
        }
    }

    Scope (_GPE)
    {
        /* The power button, a control-method one, on GPE 0x1D. */
        Method (_L1D, 0, NotSerialized)
        {
            Notify (\_SB.PWRB, 0x80)
        }
    }
}
