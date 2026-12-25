<?xml version="1.0" encoding="utf-8" ?>
<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
  <xsl:output method="html" omit-xml-declaration="yes" indent="no" />
  <xsl:template match="/catalog"><ul><xsl:for-each select="section"><li><strong><xsl:value-of select="@name" /></strong> (<xsl:value-of select="count(item)" />)</li></xsl:for-each></ul></xsl:template>
</xsl:stylesheet>